package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"mime"
	"net/http"
)

// lanTokenHooks lets bridge tests avoid starting a managed Runtime.
type lanTokenHooks struct {
	resetLanToken  func(context.Context) (string, error)
	revokeLanToken func(context.Context) error
}

func (d *desktop) lanActionRoute(w http.ResponseWriter, r *http.Request, hooks ...lanTokenHooks) bool {
	switch r.URL.Path {
	case "/api/lan-set", "/api/lan-token-reset", "/api/lan-token-revoke":
	default:
		return false
	}
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	writeError := func(status int, err error) {
		w.WriteHeader(status)
		json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": err.Error()})
	}
	media, _, mediaErr := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if r.Method != http.MethodPost || r.Header.Get("X-Respire-Client") != "1" || mediaErr != nil || media != "application/json" {
		writeError(http.StatusForbidden, errors.New("Desktop LAN action requires a JSON POST from the client"))
		return true
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, 4096))
	var input actionInput
	if err == nil {
		input, err = decodeActionBody(body)
	}
	var fields map[string]json.RawMessage
	if err == nil {
		err = json.Unmarshal(body, &fields)
		if err == nil && (fields == nil || r.URL.Path == "/api/lan-set" && (len(fields) != 1 || string(fields["enabled"]) == "null" || fields["enabled"] == nil) || r.URL.Path != "/api/lan-set" && len(fields) != 0) {
			err = errors.New("Invalid LAN action fields")
		}
	}
	if err != nil {
		writeError(http.StatusBadRequest, err)
		return true
	}
	var tokenHooks lanTokenHooks
	if len(hooks) > 0 {
		tokenHooks = hooks[0]
	}
	var result any
	switch r.URL.Path {
	case "/api/lan-set":
		result, err = d.m.SetAllowLan(r.Context(), input.Enabled)
		if err == nil {
			if input.Enabled {
				d.telemetry.action(d, "lan.toggle_on")
			} else {
				d.telemetry.action(d, "lan.toggle_off")
			}
		}
	case "/api/lan-token-reset":
		var token string
		reset := tokenHooks.resetLanToken
		if reset == nil {
			reset = d.m.ResetLanToken
		}
		token, err = reset(r.Context())
		result = map[string]any{"token": token, "lanTokenSource": "hash", "displayedOnce": true}
	case "/api/lan-token-revoke":
		revoke := tokenHooks.revokeLanToken
		if revoke == nil {
			revoke = d.m.RevokeLanToken
		}
		err = revoke(r.Context())
		result = map[string]any{"revoked": true, "lanTokenSource": "none"}
	}
	if err != nil {
		writeError(http.StatusInternalServerError, err)
	} else {
		json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": result})
	}
	return true
}
