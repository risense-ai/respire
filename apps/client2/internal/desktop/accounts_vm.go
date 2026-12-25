package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"strings"
	"sync"
	"time"

	"respire-client2/internal/host"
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
		resp := map[string]any{"pendingAuth": d.authHub.snapshot(ops)}
		if env, err := d.runDesktopOp(ctx, "account_list", nil, false); err != nil {
			resp["accountsError"] = cleanDisplayText(err.Error())
		} else {
			resp["accounts"] = env
		}
		if env, err := d.runDesktopOp(ctx, "space_list", nil, false); err != nil {
			resp["spacesError"] = cleanDisplayText(err.Error())
		} else {
			resp["spaces"] = env
		}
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
		if err := decodeClientJSON(w, r, 8192, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errClientForbidden) {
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
		if err := decodeClientJSON(w, r, 8192, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errClientForbidden) {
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
							if !env.Summary.Session.HasToken {
								var doc map[string]any
								if json.Unmarshal(raw, &doc) == nil {
									summary, _ := doc["summary"].(map[string]any)
									if summary == nil {
										summary = map[string]any{}
										doc["summary"] = summary
									}
									sess, _ := summary["session"].(map[string]any)
									if sess == nil {
										sess = map[string]any{}
										summary["session"] = sess
									}
									sess["has_token"] = true
									if patched, mErr := json.Marshal(doc); mErr == nil {
										lastStatus = patched
									}
								}
							}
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
		if err := decodeClientJSON(w, r, 8192, &input); err != nil {
			status := http.StatusBadRequest
			if errors.Is(err, errClientForbidden) {
				status = http.StatusForbidden
			}
			writeErr(status, err)
			return true
		}
		ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
		defer cancel()
		addrJSON, _ := json.Marshal(map[string]string{"addr": strings.TrimSpace(input.Addr)})
		if _, err := d.runDesktopOp(ctx, "server_set", addrJSON, true); err != nil {
			writeErr(http.StatusInternalServerError, err)
			return true
		}
		autoJSON, _ := json.Marshal(map[string]bool{"enabled": input.Autosync})
		if _, err := d.runDesktopOp(ctx, "autosync_set", autoJSON, true); err != nil {
			writeErr(http.StatusInternalServerError, err)
			return true
		}
		d.notifyUIStream()
		encode.Encode(map[string]any{"ok": true, "result": map[string]any{"saved": true}})
		return true
	}
	return false
}
