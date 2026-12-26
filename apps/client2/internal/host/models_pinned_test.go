package host

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"testing"
)

func TestPinnedModelDefaultsAndRetiredCandidates(t *testing.T) {
	for _, model := range []string{DefaultModelID, "m3"} {
		definition, variant, files, err := selectedModelVariant(model, "")
		if err != nil || len(files) != 1 || variant != definition.Variants[0].Name {
			t.Fatalf("default %s: %s %v %v", model, variant, files, err)
		}
		for _, engine := range []string{"cpu", "gpu", "npu"} {
			if err := validateModelEngine(engine); err != nil {
				t.Fatal(err)
			}
			if model == "m3" && defaultVariantFor(engine) != "quantized" {
				t.Fatalf("engine %s changed the pinned variant", engine)
			}
		}
	}
	for _, candidate := range []modelVariant{
		{Model: "granite-97m-r2", Variant: "quint8_avx2"},
		{Model: "bge-base-zh-v1.5", Variant: "quantized"},
		{Model: DefaultModelID, Variant: "standard"},
		{Model: "m3", Variant: "fp16"},
	} {
		if _, _, _, err := selectedModelVariant(candidate.Model, candidate.Variant); err == nil {
			t.Fatalf("retired candidate was selectable: %+v", candidate)
		}
	}
}

func TestCatalogKeepsEveryRetiredActiveSelection(t *testing.T) {
	for _, active := range []modelVariant{
		{Model: "granite-97m-r2", Variant: "quint8_avx2"},
		{Model: "bge-base-zh-v1.5", Variant: "quantized"},
		{Model: DefaultModelID, Variant: "standard"},
		{Model: "m3", Variant: "fp16"},
		{Model: "bge-small-zh-v1.5"}, {Model: "m3"},
	} {
		t.Run(active.Model+"/"+active.Variant, func(t *testing.T) {
			manager := v1TestManager(t, []string{"model.catalog.v2"}, func(w http.ResponseWriter, r *http.Request) {
				if r.URL.Path == "/v1/models/catalog" {
					fmt.Fprintf(w, `{"active_model_id":%q,"models":[]}`, active.Model)
					return
				}
				encoded, err := json.Marshal(active)
				if err != nil {
					t.Error(err)
					return
				}
				io.WriteString(w, `{"ok":true,"envelope":{"summary":{"active":`+string(encoded)+`}}}`)
			})
			raw, err := manager.ModelCatalogRPC(t.Context())
			if err != nil {
				t.Fatal(err)
			}
			var result struct {
				Catalog struct {
					Active string `json:"active_model_id"`
				} `json:"catalog_v1"`
				Summary struct {
					Active modelVariant `json:"active"`
				} `json:"summary"`
				Selectable []struct {
					ID string `json:"id"`
				} `json:"selectable_models"`
			}
			if err := json.Unmarshal(raw, &result); err != nil {
				t.Fatal(err)
			}
			if result.Catalog.Active != active.Model || result.Summary.Active != active || len(result.Selectable) != 2 {
				t.Fatalf("active selection changed: %s", raw)
			}
		})
	}
}
