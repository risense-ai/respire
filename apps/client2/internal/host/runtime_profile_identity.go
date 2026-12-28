package host

import (
	"context"
	"errors"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"time"
)

type runtimeProfileIdentity struct {
	SchemaVersion    uint32 `json:"schema_version"`
	InstallationRoot string `json:"installation_root"`
	Profile          string `json:"profile"`
	AccountID        string `json:"account_id"`
	HelperPID        uint32 `json:"helper_pid"`
	HelperBirth      string `json:"helper_birth"`
}

// Runtime verifies the local catalog and SQLite owner. Session hints cannot
// substitute for serving identity. This fixed read issues no launch authority.
func (m *Manager) runtimeProfileAccount(ctx context.Context, image, digest, root, profile string) (account string, err error) {
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	defer func() {
		if err != nil && ctx.Err() != nil && !errors.Is(err, ctx.Err()) {
			err = errors.Join(err, ctx.Err())
		}
	}()
	if err := ctx.Err(); err != nil {
		return "", err
	}
	actual, err := fileHash(image)
	if err := ctx.Err(); err != nil {
		return "", err
	}
	if err != nil || actual != digest {
		return "", errors.New("Runtime identity image mismatch")
	}
	birth, err := hostControlBirth(ctx)
	if err != nil {
		return "", err
	}
	_, port, err := m.runtimeAccountEndpoint()
	if err != nil {
		return "", err
	}
	cmd := exec.CommandContext(ctx, image, "--profile-identity-internal")
	cmd.Dir = filepath.Dir(image)
	configureCommand(cmd)
	cmd.Env = runtimeServingCommand(image, root, "127.0.0.1", strconv.FormatUint(port, 10), "").Env
	cmd.Env = append(cmd.Env, "RSRS_DATA_DIR="+root)
	stderr := &cappedBuffer{}
	cmd.Stderr = stderr
	input, err := cmd.StdinPipe()
	if err != nil {
		return "", err
	}
	output, err := cmd.StdoutPipe()
	if err != nil {
		input.Close()
		return "", err
	}
	if err := cmd.Start(); err != nil {
		input.Close()
		output.Close()
		return "", err
	}
	waited := false
	defer func() {
		if !waited {
			cmd.Process.Kill()
			cmd.Wait()
		}
	}()
	helperBirth, err := runtimeControlProcessBirth(ctx, cmd.Process.Pid)
	if err != nil {
		return "", err
	}
	if err := verifyHostProcess(HealthInfo{PID: uint32(cmd.Process.Pid), Exe: image}); err != nil {
		return "", err
	}
	if err := writeStartupFrame(input, startupAcquire{1, root, profile, uint32(os.Getpid()), birth}); err != nil {
		return "", err
	}
	input.Close()
	var held runtimeProfileIdentity
	if err := readStartupFrame(output, &held); err != nil {
		return "", err
	}
	var tail [1]byte
	if n, err := output.Read(tail[:]); n != 0 || err != io.EOF {
		return "", errors.New("Unexpected identity response suffix")
	}
	err = cmd.Wait()
	waited = true
	if err != nil {
		return "", err
	}
	if held.SchemaVersion != 1 || held.HelperPID != uint32(cmd.Process.Pid) ||
		helperBirth == "" || held.HelperBirth != helperBirth || !validHash(held.AccountID) ||
		!samePath(held.InstallationRoot, root) || !samePath(held.Profile, profile) {
		return "", errors.New("Runtime profile identity response mismatch")
	}
	if err := ctx.Err(); err != nil {
		return "", err
	}
	actual, err = fileHash(image)
	if err := ctx.Err(); err != nil {
		return "", err
	}
	if err != nil || actual != digest {
		return "", errors.New("Runtime identity image changed")
	}
	return held.AccountID, nil
}

func (m *Manager) selectedProfileAccount(ctx context.Context, profile string) (string, error) {
	if err := ctx.Err(); err != nil {
		return "", err
	}
	info, err := m.Installed()
	if err != nil {
		return "", err
	}
	if err := ctx.Err(); err != nil {
		return "", err
	}
	if err := m.verifyRuntimeSelection(info); err != nil {
		return "", err
	}
	if err := ctx.Err(); err != nil {
		return "", err
	}
	return m.runtimeProfileAccount(ctx, filepath.Join(m.runtimeDir(info.Version), runtimeBinary()),
		info.SHA256, m.DataRoot, profile)
}
