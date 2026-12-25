package desktop

import (
	"context"
	"fmt"
	"os/exec"
	"regexp"
	"time"
)

var integrationTelemetryTarget = regexp.MustCompile(`^[a-z0-9_-]+$`)

func (d *desktop) integrationAction(target string, enable bool, err error) {
	if !integrationTelemetryTarget.MatchString(target) {
		target = "unknown"
	}
	verb := "install"
	if !enable {
		verb = "uninstall"
	}
	name := "integration." + target + "." + verb + "_ok"
	if err != nil {
		name = "integration." + target + "." + verb + "_fail." + classifyTelemetryErr(err)
	}
	d.telemetry.action(d, name)
}

type integrationPath struct {
	path    string
	err     error
	expires time.Time
}

func (h *integrationHub) lookPath(name string) (string, error) {
	h.pathMu.Lock()
	defer h.pathMu.Unlock()
	if cached, ok := h.paths[name]; ok && time.Now().Before(cached.expires) {
		return cached.path, cached.err
	}
	path, err := exec.LookPath(name)
	if h.paths == nil {
		h.paths = map[string]integrationPath{}
	}
	h.paths[name] = integrationPath{path, err, time.Now().Add(30 * time.Second)}
	return path, err
}

func (h *integrationHub) key(kind, targetID string) string {
	if targetID != "" {
		return kind + ":" + targetID
	}
	return kind
}

func (h *integrationHub) get(kind, targetID string) (integrationJob, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	job, ok := h.jobs[h.key(kind, targetID)]
	return job, ok
}

func (h *integrationHub) step(kind, targetID string, progress int, message string) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.stepLocked(kind, targetID, progress, message)
}

func (h *integrationHub) stepLocked(kind, targetID string, progress int, message string) {
	key := h.key(kind, targetID)
	job, ok := h.jobs[key]
	if !ok || job.State != "running" {
		return
	}
	job.Progress, job.Message, job.UpdatedAt = progress, message, time.Now().UTC()
	h.jobs[key] = job
}

type integrationJobContext struct{}

func (d *desktop) integrationStep(ctx context.Context, kind, targetID string, progress int, message string) error {
	h := &d.integrations
	h.mu.Lock()
	defer h.mu.Unlock()
	if err := ctx.Err(); err != nil {
		return err
	}
	if id, ok := ctx.Value(integrationJobContext{}).(string); ok && h.jobs[h.key(kind, targetID)].ID != id {
		return context.Canceled
	}
	h.stepLocked(kind, targetID, progress, message)
	d.notifyUIStream()
	return nil
}

func (d *desktop) runIntegrationBackground(kind, targetID, startMsg string, fn func(context.Context) (string, error)) integrationJob {
	h := &d.integrations
	h.mu.Lock()
	if h.jobs == nil {
		h.jobs = map[string]integrationJob{}
		h.cancels = map[string]context.CancelFunc{}
		h.done = map[string]chan struct{}{}
	}
	key := h.key(kind, targetID)
	if cancel := h.cancels[key]; cancel != nil {
		cancel()
	}
	previous := h.done[key]
	done := make(chan struct{})
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Minute)
	h.seq++
	job := integrationJob{ID: fmt.Sprintf("int-%d-%d", time.Now().Unix(), h.seq), Kind: kind, TargetID: targetID, State: "running", Message: startMsg, UpdatedAt: time.Now().UTC()}
	ctx = context.WithValue(ctx, integrationJobContext{}, job.ID)
	h.jobs[key], h.cancels[key], h.done[key] = job, cancel, done
	h.mu.Unlock()
	d.notifyUIStream()
	go func() {
		defer cancel()
		defer close(done)
		// Join the previous writer before touching the same target's files.
		if previous != nil {
			<-previous
		}
		var msg string
		err := ctx.Err()
		if err == nil {
			msg, err = fn(ctx)
		}
		if err == nil {
			err = ctx.Err()
		}
		h.pathMu.Lock()
		h.paths = nil
		h.pathMu.Unlock()
		h.mu.Lock()
		if current := h.jobs[key]; current.ID == job.ID {
			current.UpdatedAt = time.Now().UTC()
			if err != nil {
				current.State, current.Error, current.Message = "failed", err.Error(), ""
			} else {
				current.State, current.Progress, current.Message = "done", 100, msg
			}
			h.jobs[key] = current
			delete(h.cancels, key)
			delete(h.done, key)
		}
		h.mu.Unlock()
		d.notifyUIStream()
	}()
	return job
}
