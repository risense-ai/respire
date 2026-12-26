package desktop

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"reflect"
	"strings"
	"testing"

	"respire-client2/internal/host"
	"respire-client2/internal/i18n"
)

func TestPreferencesContractReflection(t *testing.T) {
	intentionallyNonPatchable := map[string]string{}
	var prefs host.Preferences
	prefType := reflect.TypeOf(prefs)
	fields := make(map[string]reflect.StructField)
	for _, field := range reflect.VisibleFields(prefType) {
		key, _, _ := strings.Cut(field.Tag.Get("json"), ",")
		if field.IsExported() && key != "" && key != "-" {
			fields[key] = field
		}
	}
	for key := range intentionallyNonPatchable {
		if _, ok := fields[key]; !ok {
			t.Errorf("non-patchable key %q has no Preferences field", key)
		}
	}
	inputs := make(map[string]reflect.Kind)
	for _, field := range reflect.VisibleFields(reflect.TypeOf(actionInput{})) {
		key, _, _ := strings.Cut(field.Tag.Get("json"), ",")
		if field.IsExported() {
			inputs[key] = field.Type.Kind()
		}
	}
	keys := make(map[string]bool)
	targets := preferencePatchTargets(&prefs)
	for _, key := range preferencePatchKeys {
		if _, ok := fields[key]; !ok || keys[key] {
			t.Errorf("unbacked or duplicate allowlist key %q", key)
		}
		keys[key] = true
	}
	for key := range targets {
		if _, ok := fields[key]; !ok {
			t.Errorf("unbacked patch target %q", key)
		}
	}
	for key, field := range fields {
		if _, excluded := intentionallyNonPatchable[key]; excluded {
			if _, hasTarget := targets[key]; keys[key] || hasTarget {
				t.Errorf("excluded field %q is patchable", key)
			}
			continue
		}
		if !keys[key] {
			t.Errorf("missing allowlist key %q", key)
		}
		wantTarget := reflect.ValueOf(&prefs).Elem().FieldByIndex(field.Index).Addr().Interface()
		if targets[key] != wantTarget {
			t.Errorf("patch target %q must point to Preferences.%s", key, field.Name)
		}
		kind := field.Type.Kind()
		if (kind != reflect.Bool && kind != reflect.Int && kind != reflect.String) || inputs[key] != kind {
			t.Errorf("actionInput field %q has kind %v, want %v", key, inputs[key], kind)
		}
	}
}

// The POST /api/* shape check must carry one JSON field per patchable
// preference key: the completion step of the onboarding wizard posts only
// onboarding keys, and a shape check without them rejects a valid patch
// with `json: unknown field "onboardingCompleted"`.
func TestDecodeActionBodyAcceptsEveryPreferenceKey(t *testing.T) {
	var prefs host.Preferences
	targets := preferencePatchTargets(&prefs)
	body := map[string]any{}
	for _, key := range preferencePatchKeys {
		switch targets[key].(type) {
		case *bool:
			body[key] = true
		case *int:
			body[key] = 1
		case *string:
			body[key] = "x"
		default:
			t.Fatalf("preference key %s has unsupported target type %T", key, targets[key])
		}
	}
	data, err := json.Marshal(body)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := decodeActionBody(data); err != nil {
		t.Fatalf("shape check rejected the full preference patch: %v", err)
	}
}

func TestDecodeActionBodyAcceptsWizardCompletionPatch(t *testing.T) {
	input, err := decodeActionBody([]byte(`{"onboardingCompleted":true,"onboardingStep":"done"}`))
	if err != nil {
		t.Fatalf("wizard completion patch must pass the shape check: %v", err)
	}
	if !input.OnboardingCompleted || input.OnboardingStep != "done" {
		t.Fatalf("decoded fields mismatch, got %+v", input)
	}
}

func TestDecodeActionBodyStillRejectsUnknownAndTrailing(t *testing.T) {
	if _, err := decodeActionBody([]byte(`{"modelMirror":42}`)); err == nil {
		t.Fatal("invalid field types must stay rejected")
	}
	if _, err := decodeActionBody([]byte(`{"noSuchField":1}`)); err == nil {
		t.Fatal("unknown fields must stay rejected")
	}
	if _, err := decodeActionBody([]byte(`{"theme":"dark"} {"theme":"light"}`)); err == nil {
		t.Fatal("trailing JSON objects must stay rejected")
	}
}

func TestOpenReleasesRouteAcceptsTarget(t *testing.T) {
	d := &desktop{}
	r := httptest.NewRequest("POST", "/api/open-releases", strings.NewReader(`{"target":"unknown"}`))
	r.Header.Set("X-Respire-Client", "1")
	r.Header.Set("Content-Type", "application/json")
	w := httptest.NewRecorder()
	d.handler(http.NotFoundHandler()).ServeHTTP(w, r)

	var response struct {
		OK    bool   `json:"ok"`
		Error string `json:"error"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &response); err != nil {
		t.Fatalf("invalid JSON response: %v (%s)", err, w.Body.String())
	}
	if response.OK || response.Error != i18n.Message6cb2dab1c83226a7 {
		t.Fatalf("got ok=%v error=%q, want error=%q", response.OK, response.Error, i18n.Message6cb2dab1c83226a7)
	}
}

func TestResolveReleaseOpenURL(t *testing.T) {
	const monorepoReleases = "https://github.com/risense-ai/respire/releases"
	pluginID := integrationCatalog[0].repo
	cases := []struct {
		name      string
		clientVer string
		target    string
		wantURL   string
		wantOK    bool
	}{
		{"client-no-ver", "", "client", monorepoReleases, true},
		{"client-with-ver", "2.0.0", "client", monorepoReleases + "/tag/client2-v2.0.0", true},
		{"client-mirror", "2.0.0", "client-mirror", "https://gh-proxy.com/" + monorepoReleases + "/tag/client2-v2.0.0", true},
		{"cli", "2.0.0", "cli", monorepoReleases, true},
		{"cli-mirror", "2.0.0", "cli-mirror", "https://gh-proxy.com/" + monorepoReleases, true},
		{"unknown", "2.0.0", "unknown", "", false},
		{"unknown-plugin", "2.0.0", "plugin-nonexistent", "", false},
	}
	if pluginID != "" {
		cases = append(cases,
			struct {
				name, clientVer, target, wantURL string
				wantOK                           bool
			}{"plugin", "2.0.0", "plugin-" + pluginID, "https://github.com/risense-ai/" + pluginID, true},
			struct {
				name, clientVer, target, wantURL string
				wantOK                           bool
			}{"plugin-mirror", "2.0.0", "plugin-mirror-" + pluginID, "https://gh-proxy.com/https://github.com/risense-ai/" + pluginID, true},
		)
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got, ok := resolveReleaseOpenURL(tc.clientVer, tc.target)
			if ok != tc.wantOK || got != tc.wantURL {
				t.Fatalf("resolveReleaseOpenURL(%q, %q) = (%q, %v), want (%q, %v)", tc.clientVer, tc.target, got, ok, tc.wantURL, tc.wantOK)
			}
		})
	}
}
