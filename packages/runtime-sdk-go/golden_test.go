package runtimesdk

import (
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"testing"
)

func golden(t *testing.T, file string, dto any) {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("..", "..", "contracts", "runtime-api", "fixtures", file))
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(data, dto); err != nil {
		t.Fatal(err)
	}
	encoded, err := json.Marshal(dto)
	if err != nil {
		t.Fatal(err)
	}
	var before, after any
	if err := json.Unmarshal(data, &before); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(encoded, &after); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(before, after) {
		t.Fatalf("golden JSON changed after typed round trip:\ninput:  %s\noutput: %s", data, encoded)
	}
}

func TestLibraryCreationFixture(t *testing.T) {
	data, err := os.ReadFile("../../test-cases/fixtures/runtime-library-create.json")
	if err != nil {
		t.Fatal(err)
	}
	var fixture struct {
		Health      HealthResponse
		Destination CreateLocalLibraryJSONRequestBody
		Created     struct {
			Local CreateLocalLibrary201JSONResponseBodyLocal
		}
	}
	if err := json.Unmarshal(data, &fixture); err != nil {
		t.Fatal(err)
	}
	h := fixture.Health
	if h.Readiness == nil || h.Readiness.Local != RuntimeReadinessLocalUninitialized || h.Generation == nil || h.DataDir == nil ||
		fixture.Destination != (LocalLibraryDestination{InstanceId: h.InstanceId, Generation: *h.Generation, DataDir: *h.DataDir}) ||
		fixture.Created.Local != CreateLocalLibrary201JSONResponseBodyLocalReady {
		t.Fatal("inconsistent library creation fixture")
	}
}

func TestGoldenRoundTrips(t *testing.T) {
	t.Run("legacy health", func(t *testing.T) { golden(t, "health-legacy.json", &HealthResponse{}) })
	t.Run("readiness", func(t *testing.T) {
		var health HealthResponse
		golden(t, "health-readiness.json", &health)
		state := health.Readiness
		if state == nil || !state.Local.Valid() || !state.Migration.Valid() || !state.Sync.Valid() {
			t.Fatalf("invalid readiness: %+v", state)
		}
	})
	t.Run("problem", func(t *testing.T) { golden(t, "problem-details.json", &ProblemDetails{}) })
	t.Run("operation", func(t *testing.T) { golden(t, "operation-event.json", &OperationEvent{}) })
	t.Run("memory", func(t *testing.T) { golden(t, "memory-item.json", &MemoryItem{}) })
	t.Run("catalog", func(t *testing.T) { golden(t, "model-catalog-response.json", &ModelCatalogResponse{}) })
}

func TestMemoryCandidatesPaginationRoundTrip(t *testing.T) {
	reqJSON := []byte(`{"content":"draft","cursor":"cur-1","limit":20,"space_id":"main"}`)
	var req MemoryCandidatesRequest
	if err := json.Unmarshal(reqJSON, &req); err != nil {
		t.Fatal(err)
	}
	if req.Limit == nil || *req.Limit != 20 || !req.Cursor.IsSpecified() || req.Cursor.MustGet() != "cur-1" {
		t.Fatalf("unexpected candidates request: %+v", req)
	}
	respJSON := []byte(`{"limit":20,"merge":[{"entry":{"id":"m-1"},"score":0.82}],"next_cursor":"cur-2","parent":[],"retrieval_revision":42,"total_candidates":25,"truncated":true}`)
	var resp MemoryCandidatesResponse
	if err := json.Unmarshal(respJSON, &resp); err != nil {
		t.Fatal(err)
	}
	if resp.Limit == nil || *resp.Limit != 20 || resp.Truncated == nil || !*resp.Truncated || resp.TotalCandidates == nil || *resp.TotalCandidates != 25 || resp.RetrievalRevision == nil || *resp.RetrievalRevision != 42 || !resp.NextCursor.IsSpecified() || resp.NextCursor.MustGet() != "cur-2" {
		t.Fatalf("unexpected candidates response: %+v", resp)
	}
	problemJSON := []byte(`{"candidates":{"merge":[{"entry":{"id":"m-1"},"score":0.82}],"parent":[]},"code":"candidate_review_required","detail":"Qualifying merge or parent candidates must be read before creating a new important memory.","limit":20,"next_cursor":"cur-2","retrieval_revision":42,"retryable":false,"status":422,"title":"Candidate review required","total_candidates":25,"truncated":true,"type":"https://respire.dev/problems/candidate-review-required"}`)
	var problem CandidateReviewProblem
	if err := json.Unmarshal(problemJSON, &problem); err != nil {
		t.Fatal(err)
	}
	if problem.Code != "candidate_review_required" || problem.Status != 422 || problem.Limit != 20 || !problem.Truncated || problem.TotalCandidates != 25 || problem.RetrievalRevision != 42 || !problem.NextCursor.IsSpecified() || problem.NextCursor.MustGet() != "cur-2" {
		t.Fatalf("unexpected candidate review problem: %+v", problem)
	}
}
