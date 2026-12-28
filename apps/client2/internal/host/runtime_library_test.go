package host

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"testing"
)

func TestExplicitLibraryCreation(t *testing.T) {
	t.Setenv("RSRS_RPC_TOKEN", "synthetic")
	root := t.TempDir()
	// Any attempt to open a cloud session as a file will fail.
	if err := os.Mkdir(filepath.Join(root, "session.json"), 0700); err != nil {
		t.Fatal(err)
	}
	destination := LibraryDestination{InstanceId: "fixture", Generation: 7, DataDir: root}
	fresh := map[string]any{"status": "degraded", "instance_id": "fixture", "generation": 7, "data_dir": root,
		"capabilities": []string{"readiness.v1", "library.create.v1"}, "store_ready": false,
		"readiness": map[string]string{"local": "uninitialized", "migration": "unknown", "sync": "unavailable"}}
	var posts int
	status := 201
	reply := "ready"
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer synthetic" {
			t.Error("missing loopback bearer")
		}
		w.Header().Set("Content-Type", "application/json")
		switch r.Method + " " + r.URL.RequestURI() {
		case "GET /v1/health":
			json.NewEncoder(w).Encode(fresh)
		case "POST /v1/library/create":
			posts++
			var body map[string]any
			if json.NewDecoder(r.Body).Decode(&body) != nil || !reflect.DeepEqual(body, map[string]any{
				"data_dir": root, "instance_id": "fixture", "generation": float64(7)}) {
				t.Error("wrong SDK body", body)
			}
			w.WriteHeader(status)
			json.NewEncoder(w).Encode(map[string]string{"local": reply})
		default:
			t.Error("unexpected request", r.URL)
		}
	}))
	defer server.Close()
	m := &Manager{Endpoint: server.URL, DataRoot: root, localClient: server.Client()}
	ctx := context.Background()
	raw, err := m.RuntimeStatus(ctx)
	var snapshot struct {
		Summary struct {
			Destination LibraryDestination `json:"library_destination"`
		}
	}
	if err != nil || json.Unmarshal(raw, &snapshot) != nil || snapshot.Summary.Destination != destination || posts != 0 {
		t.Fatalf("unexpected discovery %s %v", raw, err)
	}
	for field, value := range map[string]any{"generation": 8, "instance_id": "replacement", "data_dir": t.TempDir(),
		"status": "starting", "capabilities": []string{"readiness.v1"}, "store_ready": true, "readiness": nil} {
		original := fresh[field]
		fresh[field] = value
		if m.CreateLocalLibrary(ctx, destination) == nil || posts != 0 {
			t.Fatalf("accepted changed %s", field)
		}
		fresh[field] = original
	}
	if err := m.CreateLocalLibrary(ctx, destination); err != nil || posts != 1 {
		t.Fatalf("creation: %v, posts=%d", err, posts)
	}
	reply = "other"
	if m.CreateLocalLibrary(ctx, destination) == nil || posts != 2 {
		t.Fatal("invalid receipt")
	}
	status = 409
	if m.CreateLocalLibrary(ctx, destination) == nil || posts != 3 {
		t.Fatal("conflict")
	}
	for _, endpoint := range []string{"http://192.0.2.1:1", "http://example.invalid", server.URL + "/path", "http://127.0.0.1:0"} {
		if localRuntimeEndpoint(endpoint) {
			t.Fatal("unsafe endpoint", endpoint)
		}
	}
}
