package desktop

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"slices"
	"testing"

	"respire-client2/internal/host"
)

func TestModelProbeHubScopeAndEviction(t *testing.T) {
	var hub modelProbeHub
	s1 := modelScopeKey(host.HealthInfo{InstanceID: "inst-1", AccountID: "acc-1", Generation: 1})
	s2 := modelScopeKey(host.HealthInfo{InstanceID: "inst-1", AccountID: "acc-2", Generation: 1})

	hub.mark(s1, "bge-m3", "quantized", "gpu", true)
	hub.mark(s1, "granite-311m-r2", "quint8_avx2", "cpu", true)
	if got := hub.list(s1); !slices.Equal(got, []string{"granite-311m-r2:quint8_avx2:cpu", "m3:quantized:gpu"}) {
		t.Fatalf("unexpected probed list: %v", got)
	}
	if got := hub.list(s2); len(got) != 0 {
		t.Fatalf("expected empty list for different scope, got %v", got)
	}
	// Failed probe evicts combo.
	hub.mark(s1, "m3", "quantized", "gpu", false)
	if got := hub.list(s1); !slices.Equal(got, []string{"granite-311m-r2:quint8_avx2:cpu"}) {
		t.Fatalf("expected failed probe evicted, got %v", got)
	}
	// Delete clears across all engines.
	hub.mark(s1, "granite-311m-r2", "quint8_avx2", "npu", true)
	hub.clearVariant("granite-311m-r2", "quint8_avx2")
	if got := hub.list(s1); len(got) != 0 {
		t.Fatalf("expected cleared variant empty, got %v", got)
	}
	// New scope resets previous combos.
	hub.mark(s1, "m3", "quantized", "cpu", true)
	hub.mark(s2, "granite-97m-r2", "quint8_avx2", "cpu", true)
	if got := hub.list(s1); len(got) != 0 {
		t.Fatalf("expected old scope reset, got %v", got)
	}
	if got := hub.list(s2); !slices.Equal(got, []string{"granite-97m-r2:quint8_avx2:cpu"}) {
		t.Fatalf("unexpected s2 list: %v", got)
	}
}

func TestModelsVMRouteMethodAndShape(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.NotFound(w, r)
	}))
	defer srv.Close()

	root := t.TempDir()
	t.Setenv("RSRS_DATA_DIR", root)
	t.Setenv("RSRS_RPC_PORT", "15199")
	m, err := host.New()
	if err != nil {
		t.Fatal(err)
	}
	m.Endpoint = srv.URL
	d := &desktop{m: m}
	postReq := httptest.NewRequest(http.MethodPost, "/api/models-vm", nil)
	postRec := httptest.NewRecorder()
	if !d.modelsVMRoute(postRec, postReq) || postRec.Code != http.StatusMethodNotAllowed {
		t.Fatalf("expected 405 for POST /api/models-vm, got %d", postRec.Code)
	}

	getReq := httptest.NewRequest(http.MethodGet, "/api/models-vm", nil)
	getRec := httptest.NewRecorder()
	if !d.modelsVMRoute(getRec, getReq) || getRec.Code != http.StatusOK {
		t.Fatalf("expected 200 for GET /api/models-vm, got %d body=%s", getRec.Code, getRec.Body.String())
	}
	var env struct {
		OK     bool `json:"ok"`
		Result struct {
			Probed      []string       `json:"probed"`
			Inventories map[string]any `json:"inventories"`
		} `json:"result"`
	}
	if err := json.Unmarshal(getRec.Body.Bytes(), &env); err != nil || !env.OK {
		t.Fatalf("invalid models-vm response: err=%v body=%s", err, getRec.Body.String())
	}
	if env.Result.Probed == nil || env.Result.Inventories == nil {
		t.Fatalf("expected non-nil probed/inventories maps: %s", getRec.Body.String())
	}
}
