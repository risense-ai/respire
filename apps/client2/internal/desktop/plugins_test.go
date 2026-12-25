package desktop

import (
	"context"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"runtime"
	"strings"
	"testing"
	"time"
)

func TestPluginInstallAndRemoveCommands(t *testing.T) {
	var d desktop
	path := filepath.Join(t.TempDir(), "local plugin")
	spec, _ := pluginByID("respire-codex")
	got, err := d.pluginCommands(spec, path)
	want := []pluginCommand{
		{name: "codex", args: []string{"plugin", "marketplace", "add", path}},
		{name: "codex", args: []string{"plugin", "add", "respire@rsrsai"}},
	}
	if err != nil || !reflect.DeepEqual(got, want) {
		t.Fatalf("Codex commands=%+v err=%v", got, err)
	}
	cases := map[string][]string{
		"respire-codex":   {"plugin", "remove", "respire@rsrsai"},
		"respire-dsh":     {"plugin", "--profile", "desktop", "remove", "@rsrsai/dsh"},
		"respire-pi":      {"uninstall", "npm:@rsrsai/pi"},
		"respire-qoder":   {"plugins", "uninstall", "respire-qoder@risense"},
		"respire-dimcode": {"plugin", "uninstall", "respire@risense"},
	}
	for repo, args := range cases {
		spec, _ := pluginByID(repo)
		commands := pluginRemoveCommands(spec)
		if len(commands) != 1 || commands[0].name != spec.command || !reflect.DeepEqual(commands[0].args, args) {
			t.Fatalf("%s removal=%+v", repo, commands)
		}
	}
	for _, spec := range pluginSpecs {
		want := spec.repo != "respire-dsh" && spec.repo != "respire-pi"
		if pluginNeedsGitSource(spec.repo) != want {
			t.Fatalf("unexpected source requirement: %s", spec.repo)
		}
	}
}

func TestIntegrationLookPathCacheExpiresAndInvalidates(t *testing.T) {
	var d desktop
	bin := t.TempDir()
	t.Setenv("PATH", bin)
	name := "respire-test-agent"
	path := filepath.Join(bin, name)
	if runtime.GOOS == "windows" {
		path += ".exe"
	}
	if _, err := d.integrations.lookPath(name); err == nil {
		t.Fatal("expected missing command")
	}
	if err := os.WriteFile(path, []byte("test executable"), 0700); err != nil {
		t.Fatal(err)
	}
	if _, err := d.integrations.lookPath(name); err == nil {
		t.Fatal("negative lookup was not cached")
	}
	d.integrations.pathMu.Lock()
	cached := d.integrations.paths[name]
	cached.expires = time.Now().Add(-time.Second)
	d.integrations.paths[name] = cached
	d.integrations.pathMu.Unlock()
	if got, err := d.integrations.lookPath(name); err != nil || got != path {
		t.Fatalf("expired lookup=%q err=%v", got, err)
	}
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if _, err := d.integrations.lookPath(name); err != nil {
		t.Fatal("positive lookup was not cached")
	}
	d.runIntegrationBackground("cli", "", "Testing", func(context.Context) (string, error) { return "Done", nil })
	waitIntegrationJob(t, &d, "cli", "")
	if _, err := d.integrations.lookPath(name); err == nil {
		t.Fatal("completed job did not invalidate PATH cache")
	}
}

func TestPluginSourceMirrorFallback(t *testing.T) {
	d, home := newIntegrationTestDesktop(t)
	bin := filepath.Join(home, "bin")
	if err := os.MkdirAll(bin, 0700); err != nil {
		t.Fatal(err)
	}
	// This local executable records the real process argv and simulates Git;
	// none of the test cases can reach the network.
	source := filepath.Join(bin, "git.go")
	const fixture = `package main
import ("encoding/json"; "os"; "os/exec"; "path/filepath"; "strings"; "time")
func main() {
 if heartbeat := os.Getenv("RESPIRE_TEST_CHILD_HEARTBEAT"); heartbeat != "" {
  if len(os.Args)>1 && os.Args[1] == "child" { for { os.WriteFile(heartbeat,[]byte(time.Now().String()),0600); time.Sleep(20*time.Millisecond) } }
  child := exec.Command(os.Args[0],"child"); child.Stdout=os.Stdout; child.Stderr=os.Stderr
  if child.Start() != nil { os.Exit(2) }; child.Wait(); return
 }
 f, err := os.OpenFile(os.Getenv("RESPIRE_TEST_GIT_LOG"), os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0600)
 if err != nil { os.Exit(2) }; json.NewEncoder(f).Encode(os.Args[1:]); f.Close()
 for _, arg := range os.Args[1:] { if strings.HasPrefix(arg,"https://github.com/") { os.Exit(1) } }
 for _, arg := range os.Args[1:] { if arg == "clone" { if os.MkdirAll(filepath.Join(os.Args[len(os.Args)-1],".git"),0700) != nil { os.Exit(2) } } }
}`
	if err := os.WriteFile(source, []byte(fixture), 0600); err != nil {
		t.Fatal(err)
	}
	exe := filepath.Join(bin, "git")
	if runtime.GOOS == "windows" {
		exe += ".exe"
	}
	build := exec.Command("go", "build", "-o", exe, source)
	if output, err := build.CombinedOutput(); err != nil {
		t.Fatalf("build fake Git: %v\n%s", err, output)
	}
	t.Setenv("PATH", bin)
	log := filepath.Join(home, "git-log.jsonl")
	t.Setenv("RESPIRE_TEST_GIT_LOG", log)
	readCalls := func() [][]string {
		t.Helper()
		data, err := os.ReadFile(log)
		if err != nil {
			t.Fatal(err)
		}
		var calls [][]string
		for _, line := range strings.Split(strings.TrimSpace(string(data)), "\n") {
			var args []string
			if err := json.Unmarshal([]byte(line), &args); err != nil {
				t.Fatal(err)
			}
			calls = append(calls, args)
		}
		return calls
	}
	path := d.pluginPath("respire-codex")
	if err := d.syncPluginSource(context.Background(), path, "respire-codex", false); err != nil {
		t.Fatal(err)
	}
	calls := readCalls()
	flags := []string{"-c", "http.connectTimeout=10", "-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=15"}
	for _, args := range calls {
		if len(args) < len(flags) || !reflect.DeepEqual(args[:len(flags)], flags) {
			t.Fatalf("missing Git limits: %v", args)
		}
	}
	if len(calls) != 2 || calls[0][11] != pluginRepo("respire-codex", false) || calls[1][11] != pluginRepo("respire-codex", true) {
		t.Fatalf("expected direct then mirror clone: %v", calls)
	}
	if err := os.WriteFile(log, nil, 0600); err != nil {
		t.Fatal(err)
	}
	// Existing sources must fetch the chosen URL, rather than their old origin.
	if err := d.syncPluginSource(context.Background(), path, "respire-codex", true); err != nil {
		t.Fatal(err)
	}
	calls = readCalls()
	if len(calls) != 2 || calls[0][6] != "fetch" || calls[0][9] != pluginRepo("respire-codex", true) || calls[1][6] != "merge" {
		t.Fatalf("unexpected mirror update: %v", calls)
	}
	if err := os.Remove(log); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if err := d.syncPluginSource(ctx, path, "respire-codex", false); err == nil {
		t.Fatal("canceled sync succeeded")
	}
	if _, err := os.Stat(log); !os.IsNotExist(err) {
		t.Fatalf("canceled sync started Git: %v", err)
	}
	// Explicit mirror selection must bypass the direct URL on its first attempt.
	if err := d.syncPluginSource(context.Background(), filepath.Join(home, "mirror-source"), "respire-codex", true); err != nil {
		t.Fatal(err)
	}
	calls = readCalls()
	if len(calls) != 1 || calls[0][11] != pluginRepo("respire-codex", true) {
		t.Fatalf("mirror preference ignored: %v", calls)
	}

	// Cancellation must terminate descendants that inherit the output pipe.
	heartbeat := filepath.Join(home, "heartbeat")
	t.Setenv("RESPIRE_TEST_CHILD_HEARTBEAT", heartbeat)
	runCtx, stop := context.WithCancel(context.Background())
	defer stop()
	done := make(chan error, 1)
	go func() { var out pluginOutput; done <- runPluginCommand(runCtx, pluginCommand{name: "git"}, &out) }()
	deadline := time.Now().Add(5 * time.Second)
	for {
		if _, err := os.Stat(heartbeat); err == nil {
			break
		}
		if time.Now().After(deadline) {
			stop()
			<-done
			t.Fatal("child process did not start")
		}
		time.Sleep(10 * time.Millisecond)
	}
	stop()
	select {
	case err := <-done:
		if err == nil {
			t.Fatal("canceled command succeeded")
		}
	case <-time.After(6 * time.Second):
		t.Fatal("canceled command remained blocked on child output")
	}
	before, err := os.ReadFile(heartbeat)
	if err != nil {
		t.Fatal(err)
	}
	time.Sleep(150 * time.Millisecond)
	after, err := os.ReadFile(heartbeat)
	if err != nil {
		t.Fatal(err)
	}
	if string(before) != string(after) {
		t.Fatal("child process survived cancellation")
	}
}
