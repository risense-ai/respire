package host

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"time"
)

const (
	hostLockSchema      = 1
	hostLockHoldTimeout = 175 * time.Second
	hostLockMaxWait     = 60 * time.Second
)

type hostLockAcquire struct {
	SchemaVersion    uint32 `json:"schema_version"`
	Kind             string `json:"kind"`
	InstallationRoot string `json:"installation_root"`
	Directory        string `json:"directory"`
	WaitMS           uint64 `json:"wait_ms"`
	ControllerPID    uint32 `json:"controller_pid"`
	ControllerBirth  string `json:"controller_birth"`
}

type hostLockHeld struct {
	SchemaVersion uint32 `json:"schema_version"`
	GuardID       string `json:"guard_id"`
	Directory     string `json:"directory"`
	HelperPID     uint32 `json:"helper_pid"`
	HelperBirth   string `json:"helper_birth"`
}

type hostLockRelease struct {
	GuardID string `json:"guard_id"`
}

type hostLockReleased struct {
	SchemaVersion uint32 `json:"schema_version"`
	GuardID       string `json:"guard_id"`
}

type runtimeHostLockAuthority struct {
	manager *Manager
}

type runtimeHostLock struct {
	mu      sync.Mutex
	done    bool
	guardID string
	cancel  context.CancelFunc
	cmd     *exec.Cmd
	input   io.WriteCloser
	output  *os.File
	exited  chan struct{}
	waitErr error
	killed  bool
	stderr  *cappedBuffer
}

func hostLockEnv(rootPath string) []string {
	env := make([]string, 0, len(os.Environ())+1)
	for _, variable := range os.Environ() {
		key, _, _ := strings.Cut(variable, "=")
		switch strings.ToUpper(key) {
		case "RSRS_DATA_DIR", "RSRS_RUNTIME_BOOT_TOKEN", "RSRS_RUNTIME_DETACHED_CHILD",
			"RSRS_SUPER", "RSRS_PASS", "RSRS_SECRET", "RSRS_SECRET_KEY",
			"ONEMEMORY_SUPER", "ONEMEMORY_PASS", "ONEMEMORY_SECRET", "ONEMEMORY_SECRET_KEY",
			"RESPIRE_SUPER", "RESPIRE_PASS", "RESPIRE_SECRET", "RESPIRE_SECRET_KEY":
			continue
		}
		env = append(env, variable)
	}
	return append(env, "RSRS_DATA_DIR="+rootPath)
}

func (a *runtimeHostLockAuthority) acquire(ctx context.Context, kind runtimeOwnershipKind, root, directory string, wait time.Duration) (io.Closer, error) {
	if a == nil || a.manager == nil {
		return nil, errRuntimeHostAuthorityUnavailable
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	m := a.manager
	info, err := m.Installed()
	if err != nil {
		return nil, err
	}
	if err := m.verifyInstalled(info); err != nil {
		return nil, err
	}
	var kindName string
	var waitMS uint64
	switch kind {
	case runtimeTakeoverOwnership:
		kindName = "takeover"
		if wait <= 0 {
			if _, hasDeadline := ctx.Deadline(); !hasDeadline {
				wait = hostLockMaxWait
			}
		}
		if wait > hostLockMaxWait {
			wait = hostLockMaxWait
		}
		if wait > 0 {
			waitMS = uint64(wait.Milliseconds())
		}
	case runtimeDirectoryOwnership:
		kindName = "directory"
		waitMS = 0
	default:
		return nil, errors.New("unsupported Runtime ownership kind")
	}
	rootPath, err := startupScopePath(root)
	if err != nil {
		return nil, err
	}
	dirPath, err := startupScopePath(directory)
	if err != nil {
		return nil, err
	}
	birth, err := hostControlBirth(ctx)
	if err != nil {
		return nil, err
	}

	// Keep the helper alive independently of the acquisition context so the
	// lock stays held until Close() even if ctx is cancelled after acquisition.
	holdCtx, cancel := context.WithTimeout(context.Background(), hostLockHoldTimeout)
	image := filepath.Join(m.runtimeDir(info.Version), runtimeBinary())
	cmd := exec.CommandContext(holdCtx, image, "--host-lock-internal")
	cmd.Dir = filepath.Dir(image)
	configureCommand(cmd)
	cmd.Env = hostLockEnv(rootPath)
	stderr := &cappedBuffer{}
	cmd.Stderr = stderr
	input, err := cmd.StdinPipe()
	if err != nil {
		cancel()
		return nil, err
	}
	output, writer, err := os.Pipe()
	if err != nil {
		input.Close()
		cancel()
		return nil, err
	}
	cmd.Stdout = writer
	if err := cmd.Start(); err != nil {
		input.Close()
		output.Close()
		writer.Close()
		cancel()
		return nil, err
	}
	writer.Close()

	lock := &runtimeHostLock{
		cancel: cancel,
		cmd:    cmd,
		input:  input,
		output: output,
		exited: make(chan struct{}),
		stderr: stderr,
	}
	go func() {
		lock.waitErr = cmd.Wait()
		close(lock.exited)
	}()

	fail := func(cause error) (io.Closer, error) {
		closeErr := lock.abort()
		wrapped := fmt.Errorf("Runtime host lock: %w", cause)
		if detail := startupDiagnostic(lock.waitErr, lock.killed, lock.stderr); detail != "" {
			wrapped = fmt.Errorf("Runtime host lock: %w (%s)", cause, detail)
		}
		return nil, errors.Join(wrapped, closeErr)
	}

	request := hostLockAcquire{
		SchemaVersion:    hostLockSchema,
		Kind:             kindName,
		InstallationRoot: rootPath,
		Directory:        dirPath,
		WaitMS:           waitMS,
		ControllerPID:    uint32(os.Getpid()),
		ControllerBirth:  birth,
	}
	type handshakeResult struct {
		held hostLockHeld
		err  error
	}
	done := make(chan handshakeResult, 1)
	go func() {
		if err := writeStartupFrame(input, request); err != nil {
			done <- handshakeResult{err: err}
			return
		}
		var held hostLockHeld
		if err := readStartupFrame(output, &held); err != nil {
			done <- handshakeResult{err: err}
			return
		}
		done <- handshakeResult{held: held}
	}()

	var held hostLockHeld
	select {
	case <-ctx.Done():
		// Abort first so the helper exits and unblocks any in-flight pipe read/write,
		// then wait for the handshake goroutine before returning.
		closeErr := lock.abort()
		<-done
		wrapped := fmt.Errorf("Runtime host lock: %w", ctx.Err())
		if detail := startupDiagnostic(lock.waitErr, lock.killed, lock.stderr); detail != "" {
			wrapped = fmt.Errorf("Runtime host lock: %w (%s)", ctx.Err(), detail)
		}
		return nil, errors.Join(wrapped, closeErr)
	case res := <-done:
		if res.err != nil {
			return fail(res.err)
		}
		held = res.held
	}

	helperBirth, birthErr := runtimeControlProcessBirth(ctx, cmd.Process.Pid)
	if birthErr != nil {
		return fail(birthErr)
	}
	if held.SchemaVersion != hostLockSchema ||
		!runtimeInstanceID.MatchString(held.GuardID) ||
		held.GuardID[14] != '4' ||
		!strings.ContainsRune("89ab", rune(held.GuardID[19])) ||
		held.HelperPID != uint32(cmd.Process.Pid) ||
		helperBirth == "" ||
		held.HelperBirth != helperBirth ||
		!samePath(held.Directory, dirPath) {
		return fail(errors.New("host lock held receipt identity mismatch"))
	}
	if err := verifyHostProcess(HealthInfo{PID: held.HelperPID, Exe: image}); err != nil {
		return fail(err)
	}
	if err := ctx.Err(); err != nil {
		return fail(err)
	}
	lock.guardID = held.GuardID
	return lock, nil
}

func (l *runtimeHostLock) Close() error {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.done {
		return nil
	}
	l.done = true
	defer l.cancel()
	if l.guardID == "" {
		return l.stopLocked()
	}
	var err error
	if writeErr := writeStartupFrame(l.input, hostLockRelease{GuardID: l.guardID}); writeErr != nil {
		err = writeErr
	} else {
		var released hostLockReleased
		if readErr := readStartupFrame(l.output, &released); readErr != nil {
			err = readErr
		} else if released.SchemaVersion != hostLockSchema || released.GuardID != l.guardID {
			err = errors.New("host lock released receipt mismatch")
		} else {
			var tail [1]byte
			if n, tailErr := l.output.Read(tail[:]); n != 0 || tailErr != io.EOF {
				err = errors.New("unexpected data after host lock released receipt")
			}
		}
	}
	stopErr := l.stopLocked()
	if err == nil {
		err = l.waitErr
	}
	if err != nil {
		if detail := startupDiagnostic(l.waitErr, l.killed, l.stderr); detail != "" {
			err = fmt.Errorf("Runtime host lock release: %w (%s)", err, detail)
		}
		return errors.Join(err, stopErr)
	}
	return stopErr
}

func (l *runtimeHostLock) abort() error {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.done {
		return nil
	}
	l.done = true
	defer l.cancel()
	return l.stopLocked()
}

func (l *runtimeHostLock) stopLocked() error {
	l.input.Close()
	var killErr error
	timer := time.NewTimer(200 * time.Millisecond)
	select {
	case <-l.exited:
		timer.Stop()
	case <-timer.C:
		killErr = l.cmd.Process.Kill()
		if killErr == nil {
			l.killed = true
		}
		<-l.exited
	}
	l.output.Close()
	if l.cmd.ProcessState == nil {
		return fmt.Errorf("host lock helper exit unconfirmed: %w", errors.Join(killErr, l.waitErr))
	}
	return nil
}
