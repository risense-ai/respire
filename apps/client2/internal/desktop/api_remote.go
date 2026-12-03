package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"mime"
	"net/http"
	"time"
)

func remoteHostAction(path string) bool {
	switch path {
	case "/api/start", "/api/stop", "/api/runtime-update", "/api/runtime-restart", "/api/autostart":
		return true
	}
	return false
}

func (d *desktop) remoteActionRoute(w http.ResponseWriter, r *http.Request) bool {
	if r.URL.Path != "/api/remote-config" && r.URL.Path != "/api/remote-token-clear" {
		return false
	}
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	fail := func(status int, message string) {
		w.WriteHeader(status)
		json.NewEncoder(w).Encode(map[string]any{"ok": false, "error": message})
	}
	media, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if r.Method != http.MethodPost || r.Header.Get("X-Respire-Client") != "1" || err != nil || media != "application/json" {
		fail(http.StatusForbidden, "Remote configuration requires a JSON POST from the client")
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
		if fields == nil {
			err = errors.New("Invalid remote action")
		}
		for key, raw := range fields {
			allowed := key == "remoteUrl" || r.URL.Path == "/api/remote-config" && (key == "mode" || key == "token")
			if !allowed || string(raw) == "null" {
				err = errors.New("Invalid remote action fields")
			}
		}
	}
	if err != nil {
		fail(http.StatusBadRequest, "Invalid remote action JSON")
		return true
	}
	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Second)
	defer cancel()
	var result any
	if r.URL.Path == "/api/remote-config" {
		result, err = d.m.ConfigureRemote(ctx, input.Mode, input.RemoteURL, input.Token)
	} else {
		err = d.m.ClearRemoteToken(ctx, input.RemoteURL)
		result = map[string]bool{"cleared": err == nil}
	}
	if err != nil {
		fail(http.StatusBadRequest, err.Error())
	} else {
		json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": result})
	}
	return true
}
