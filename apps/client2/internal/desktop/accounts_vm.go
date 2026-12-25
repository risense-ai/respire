package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
	"respire-client2/internal/host"
	"respire-client2/internal/i18n"
)

type authStateHub struct {
	mu      sync.Mutex
	pending map[string]string
}

func (a *authStateHub) set(key, requestID string) {
	if key == "" || requestID == "" {
		return
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.pending == nil {
		a.pending = map[string]string{}
	}
	a.pending[key] = requestID
}

func (a *authStateHub) delete(key string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	delete(a.pending, key)
}

func (a *authStateHub) snapshot(ops []host.Operation) map[string]string {
	states := make(map[string]string, len(ops))
	for _, op := range ops {
		states[op.ID] = op.State
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	out := map[string]string{}
	for key, id := range a.pending {
		st, ok := states[id]
		if !ok || st == "done" || st == "failed" {
			delete(a.pending, key)
			continue
		}
		out[key] = id
	}
	return out
}

func (d *desktop) runConfirmedWriteOp(ctx context.Context, name string, args json.RawMessage) error {
	id := "desktop-" + uuid.NewString()
	if _, err := d.m.Submit(name, id, args, true, ""); err != nil {
		return err
	}
	defer func() { _ = d.m.Acknowledge(id) }()
	for {
		op, err := d.m.Operation(id)
		if err != nil {
			return err
		}
		if op.State != "running" {
			if op.State != "done" {
				msg := cleanDisplayText(op.Error)
				if msg == "" {
					msg = "operation failed"
				}
				return errors.New(msg)
			}
			return nil
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(15 * time.Millisecond):
		}
	}
}

func decodeAccountActionJSON(w http.ResponseWriter, r *http.Request, out any) error {
	if r.Method != http.MethodPost || r.Header.Get("X-Respire-Client") != "1" {
		return errIntegrationForbidden
	}
	dec := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8192))
	dec.DisallowUnknownFields()
	if err := dec.Decode(out); err != nil {
		return err
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		return errors.New(i18n.Messaged8d27c196a37710e)
	}
	return nil
}

func (d *desktop) accountsVMRoute(w http.ResponseWriter, r *http.Request) bool {
	switch r.URL.Path {
	case "/api/accounts-vm", "/api/auth-pending", "/api/auth-settle", "/api/account-server-save":
	default:
		return false
	}
	encode := json.NewEncoder(w)
	writeErr := func(status int, err error) {
		w.WriteHeader(status)
		encode.Encode(map[string]any{"ok": false, "error": cleanDisplayText(err.Error())})
	}
	switch r.URL.Path {
	case "/api/accounts-vm":
		if r.Method != http.MethodGet {
			writeErr(http.StatusMethodNotAllowed, errors.New("method not allowed"))
			return true
		}
		ctx, cancel := context.WithTimeout(r.Context(), 8*time.Second)
		defer cancel()
		ops := d.m.Operations()
		resp := map[string]any{
			"pendingAuth":     d.authHub.snapshot(ops),
			"pendingRecovery": []map[string]any{},
		}
		if env, err := d.runReadOp(ctx, "account_list", nil); err != nil {
			resp["accountsError"] = cleanDisplayText(err.Error())
		} else {
			resp["accounts"] = env
		}
		if env, err := d.runReadOp(ctx, "space_list", nil); err != nil {
			resp["spacesError"] = cleanDisplayText(err.Error())
		} else {
			resp["spaces"] = env
		}
		pendingRecovery := []map[string]any{}
		for _, op := range ops {
			if !op.MaterialPending {
				continue
			}
			rec, err := d.m.Recover(op.ID)
			if err != nil {
				pendingRecovery = append(pendingRecovery, map[string]any{
					"id": op.ID, "state": "failed", "error": cleanDisplayText(err.Error()), "materialPending": true,
				})
				continue
			}
			pendingRecovery = append(pendingRecovery, map[string]any{
				"id":              rec.ID,
				"state":           rec.State,
				"error":           cleanDisplayText(rec.Error),
				"materialPending": rec.MaterialPending,
				"envelope":        rec.Envelope,
			})
		}
		resp["pendingRecovery"] = pendingRecovery
		if addr, err := d.m.DeviceServerAddress(); err != nil {
			resp["serverAddressError"] = cleanDisplayText(err.Error())
		} else {
			resp["serverAddress"] = addr
		}
		encode.Encode(map[string]any{"ok": true, "result": scrubDesktopResult(resp)})
		return true

	case "/api/auth-pending":
		var input struct {
			Key       string `json:"key"`
			RequestID string `json:"requestId"`
		}
		if err := decodeAccountActionJSON(w, r, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errIntegrationForbidden) {
				status = http.StatusForbidden
			}
			writeErr(status, err)
			return true
		}
		if input.RequestID == "" {
			d.authHub.delete(input.Key)
		} else {
			d.authHub.set(input.Key, input.RequestID)
		}
		encode.Encode(map[string]any{"ok": true, "result": d.authHub.snapshot(d.m.Operations())})
		return true

	case "/api/auth-settle":
		var input struct {
			Kind             string `json:"kind"`
			ExpectedAutosync bool   `json:"expectedAutosync"`
		}
		if err := decodeAccountActionJSON(w, r, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errIntegrationForbidden) {
				status = http.StatusForbidden
			}
			writeErr(status, err)
			return true
		}
		if input.Kind != "session" && input.Kind != "autosync" {
			writeErr(http.StatusBadRequest, errors.New("invalid auth settle kind"))
			return true
		}
		ctx, cancel := context.WithTimeout(r.Context(), 5*time.Second)
		defer cancel()
		deadline := time.Now().Add(3200 * time.Millisecond)
		var lastStatus json.RawMessage
		settled := false
		for {
			raw, sErr := d.m.RuntimeStatus(ctx)
			if sErr == nil {
				lastStatus = raw
				var env struct {
					Summary struct {
						Autosync *bool `json:"autosync"`
						Session  struct {
							HasToken bool `json:"has_token"`
						} `json:"session"`
					} `json:"summary"`
				}
				if json.Unmarshal(raw, &env) == nil {
					if input.Kind == "session" {
						if env.Summary.Session.HasToken {
							settled = true
							break
						}
						if tok, err := d.m.LocalSessionHasToken(); err == nil && tok {
							settled = true
							break
						}
					} else if env.Summary.Autosync == nil || *env.Summary.Autosync == input.ExpectedAutosync {
						settled = true
						break
					}
				}
			}
			if time.Now().After(deadline) {
				break
			}
			select {
			case <-ctx.Done():
				goto done
			case <-time.After(150 * time.Millisecond):
			}
		}
	done:
		d.notifyUIStream()
		encode.Encode(map[string]any{"ok": true, "result": map[string]any{
			"settled": settled,
			"status":  scrubDesktopResult(lastStatus),
		}})
		return true

	case "/api/account-server-save":
		var input struct {
			Addr     string `json:"addr"`
			Autosync bool   `json:"autosync"`
		}
		if err := decodeAccountActionJSON(w, r, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errIntegrationForbidden) {
				status = http.StatusForbidden
			}
			writeErr(status, err)
			return true
		}
		ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
		defer cancel()
		addrJSON, _ := json.Marshal(map[string]string{"addr": strings.TrimSpace(input.Addr)})
		if err := d.runConfirmedWriteOp(ctx, "server_set", addrJSON); err != nil {
			writeErr(http.StatusInternalServerError, err)
			return true
		}
		autoJSON, _ := json.Marshal(map[string]bool{"enabled": input.Autosync})
		if err := d.runConfirmedWriteOp(ctx, "autosync_set", autoJSON); err != nil {
			writeErr(http.StatusInternalServerError, err)
			return true
		}
		d.notifyUIStream()
		encode.Encode(map[string]any{"ok": true, "result": map[string]any{"saved": true}})
		return true
	}
	return false
}
