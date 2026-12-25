package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"sort"
	"sync"
	"time"

	"github.com/google/uuid"
	"respire-client2/internal/host"
)

var curatedModelIDs = []string{"granite-311m-r2", "granite-97m-r2", "m3", "bge-base-zh-v1.5"}

type modelProbeHub struct {
	mu     sync.Mutex
	scope  string
	combos map[string]struct{}
}

func modelScopeKey(h host.HealthInfo) string {
	if h.InstanceID == "" || h.AccountID == "" || h.Generation == 0 {
		return ""
	}
	return fmt.Sprintf("%s/%s/%d", h.InstanceID, h.AccountID, h.Generation)
}

func canonicalModelID(id string) string {
	if id == "bge-m3" {
		return "m3"
	}
	return id
}

func (p *modelProbeHub) mark(scope, model, variant, engine string, ok bool) {
	if scope == "" || model == "" || variant == "" || engine == "" {
		return
	}
	key := canonicalModelID(model) + ":" + variant + ":" + engine
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.scope != scope {
		p.scope = scope
		p.combos = map[string]struct{}{}
	}
	if p.combos == nil {
		p.combos = map[string]struct{}{}
	}
	if ok {
		p.combos[key] = struct{}{}
	} else {
		delete(p.combos, key)
	}
}

func (p *modelProbeHub) clearVariant(model, variant string) {
	if model == "" || variant == "" {
		return
	}
	prefix := canonicalModelID(model) + ":" + variant + ":"
	p.mu.Lock()
	defer p.mu.Unlock()
	for _, eng := range []string{"cpu", "gpu", "npu"} {
		delete(p.combos, prefix+eng)
	}
}

func (p *modelProbeHub) list(scope string) []string {
	p.mu.Lock()
	defer p.mu.Unlock()
	if scope == "" || p.scope != scope || len(p.combos) == 0 {
		return []string{}
	}
	out := make([]string, 0, len(p.combos))
	for k := range p.combos {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}

func (d *desktop) runDesktopOp(ctx context.Context, name string, args json.RawMessage, confirmed bool) (json.RawMessage, error) {
	id := "desktop-" + uuid.NewString()
	if _, err := d.m.Submit(name, id, args, confirmed, ""); err != nil {
		return nil, err
	}
	defer func() { _ = d.m.Acknowledge(id) }()
	for {
		op, err := d.m.Operation(id)
		if err != nil {
			return nil, err
		}
		if op.State != "running" {
			if op.State != "done" {
				msg := cleanDisplayText(op.Error)
				if msg == "" {
					msg = "operation failed"
				}
				return nil, errors.New(msg)
			}
			return scrubOperationDisplay(op).Envelope, nil
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(15 * time.Millisecond):
		}
	}
}

func (d *desktop) modelsVMRoute(w http.ResponseWriter, r *http.Request) bool {
	if r.URL.Path != "/api/models-vm" {
		return false
	}
	encode := json.NewEncoder(w)
	if r.Method != http.MethodGet {
		w.WriteHeader(http.StatusMethodNotAllowed)
		encode.Encode(map[string]any{"ok": false, "error": "method not allowed"})
		return true
	}
	ctx, cancel := context.WithTimeout(r.Context(), 8*time.Second)
	defer cancel()

	h, _, hErr := d.m.DashboardHealth(ctx)
	scope := ""
	if hErr == nil {
		scope = modelScopeKey(h)
	}

	var mu sync.Mutex
	inventories := map[string]any{}
	inventoryErrors := map[string]string{}
	var catalog, progress json.RawMessage
	telemetryScope := d.telemetry.scopeToken()
	var catErr, progErr error

	var wg sync.WaitGroup
	for _, modelID := range curatedModelIDs {
		wg.Add(1)
		go func(id string) {
			defer wg.Done()
			inv, err := d.m.ModelVariants(ctx, id)
			mu.Lock()
			if err != nil {
				inventoryErrors[id] = cleanDisplayText(err.Error())
			} else {
				inventories[id] = inv
			}
			mu.Unlock()
		}(modelID)
	}
	wg.Add(2)
	go func() {
		defer wg.Done()
		catalog, catErr = d.m.ModelCatalogRPC(ctx)
	}()
	go func() {
		defer wg.Done()
		progress, progErr = d.m.ModelProgress(ctx)
	}()
	wg.Wait()
	if catErr == nil {
		d.telemetry.observeCatalog(catalog, telemetryScope)
	}

	resp := map[string]any{
		"scope":           scope,
		"probed":          d.modelsHub.list(scope),
		"inventories":     inventories,
		"inventoryErrors": inventoryErrors,
		"operations":      d.m.Operations(),
	}
	if catErr == nil && progErr == nil {
		resp["profileState"] = map[string]any{"catalog": catalog, "progress": progress}
	}
	if env, err := d.runDesktopOp(ctx, "agent_config", nil, false); err != nil {
		resp["agentError"] = cleanDisplayText(err.Error())
	} else {
		resp["agentConfig"] = env
	}
	if env, err := d.runDesktopOp(ctx, "model_engine", nil, false); err != nil {
		resp["legacyEngineError"] = cleanDisplayText(err.Error())
	} else {
		resp["legacyEngine"] = env
	}
	if env, err := d.runDesktopOp(ctx, "classification_config", json.RawMessage(`{"backend":"ds"}`), false); err != nil {
		resp["classificationError"] = cleanDisplayText(err.Error())
	} else {
		resp["classificationConfig"] = env
	}
	encode.Encode(map[string]any{"ok": true, "result": scrubDesktopResult(resp)})
	return true
}
