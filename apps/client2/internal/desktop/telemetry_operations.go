package desktop

import (
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"time"

	runtimesdk "github.com/risense-ai/respire/packages/runtime-sdk-go"
	"respire-client2/internal/host"
)

// Track only switch receipts initiated while enabled, never operation payloads.
func (h *telemetryHub) watchSwitch(d *desktop, receipt host.ModelSwitchReceipt) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if d.m == nil || !d.m.Preferences().TelemetryEnabled || receipt.OperationAccepted == nil || receipt.OperationId == "" {
		return
	}
	if h.switches == nil {
		h.switches = map[string]bool{}
	}
	h.switches[receipt.OperationId] = true
}

func (h *telemetryHub) observeOperation(d *desktop, operation runtimesdk.OperationStatus) {
	if operation.Kind != "model_switch" || (operation.State != "completed" && operation.State != "failed" && operation.State != "cancelled") {
		return
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	tracked := h.switches[operation.OperationId]
	delete(h.switches, operation.OperationId)
	if !tracked {
		return
	}
	name := "model.switch_ok"
	if operation.State == "cancelled" {
		name = "model.switch_fail.canceled"
	}
	if operation.State == "failed" {
		detail := fmt.Sprint(operation.Error)
		if operation.Message != nil {
			detail += " " + *operation.Message
		}
		name = "model.switch_fail." + classifyTelemetryErr(errors.New(detail))
	}
	if err := h.eventLocked(d, "action", name, 0, false); err != nil {
		log.Printf("telemetry operation: %v", err)
	}
}

func (h *telemetryHub) observeOperationJSON(d *desktop, raw json.RawMessage) {
	var operation runtimesdk.OperationStatus
	if json.Unmarshal(raw, &operation) == nil {
		h.observeOperation(d, operation)
	}
}

func (h *telemetryHub) observeRuntimeHealth(d *desktop, state map[string]any) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if d == nil || d.m == nil || !d.m.Preferences().TelemetryEnabled {
		return
	}
	health, _ := state["health"].(map[string]any)
	if raw, ok := state["health"].(json.RawMessage); ok && json.Unmarshal(raw, &health) != nil {
		return
	}
	instance, _ := health["instance_id"].(string)
	http, _ := health["http_v1"].(map[string]any)
	phases, _ := http["problem_phases"].(map[string]any)
	if instance == "" || phases == nil {
		return
	}

	baseline := h.runtimeInstance == ""
	if instance != h.runtimeInstance {
		if _, retired := h.runtimeSeen[instance]; retired {
			return
		}
		if baseline {
			h.runtimeSeen = map[string]struct{}{}
		}
		h.runtimeSeen[instance] = struct{}{}
		h.runtimeInstance = instance
		h.runtimePhases = map[string]int{}
	}
	now := time.Now()
	day := telemetryDay(now)
	changed := false
	for _, phase := range []string{"queue_full", "queue_timeout", "check_timeout", "store_not_ready", "commit_unknown"} {
		current, ok := phases[phase].(int)
		if !ok {
			n, ok := phases[phase].(float64)
			if !ok || float64(int(n)) != n {
				continue
			}
			current = int(n)
		}
		prev := h.runtimePhases[phase]
		if current <= prev {
			continue
		}
		h.runtimePhases[phase] = current
		if baseline {
			continue
		}
		if !changed {
			if err := h.initLocked(d); err != nil {
				log.Printf("telemetry runtime health: %v", err)
				return
			}
			h.pruneLocked(now)
		}
		name := "runtime.http_problem." + phase
		daily := telemetryGet(h.store.Daily, day)
		delta := min(current-prev, 100000-daily.Actions[name])
		if delta > 0 {
			pending := telemetryGet(h.store.Pending, day)
			daily.Actions[name] += delta
			pending.Actions[name] = min(100000, pending.Actions[name]+delta)
			changed = true
		}
	}
	if changed {
		if err := h.persistLocked(d); err != nil {
			log.Printf("telemetry runtime health: %v", err)
		}
	}
}
