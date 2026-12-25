package desktop

import (
	"encoding/json"
	"errors"
	"fmt"
	"log"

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
