package host

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestDevClientVersionSelectsDevChannelInMemoryOnly(t *testing.T) {
	m, err := newCLIInstaller(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct{ version, want string }{
		{"", "stable"},
		{"2.1.2", "stable"},
		{"2.1.2-dev.0", "dev"},
		{"v2.1.2-dev.0", "dev"},
	} {
		m.ClientVersion = tc.version
		p := m.Preferences()
		if p.RuntimeChannel != tc.want || p.ClientChannel != tc.want {
			t.Fatalf("version %q: runtime=%q client=%q, want both %q", tc.version, p.RuntimeChannel, p.ClientChannel, tc.want)
		}
		if m.prefs.RuntimeChannel != "stable" || m.prefs.ClientChannel != "stable" {
			t.Fatalf("version %q: Preferences changed stored channels", tc.version)
		}
		if err := m.SavePreferences(p); err != nil {
			t.Fatal(err)
		}
		data, err := os.ReadFile(filepath.Join(m.Root, "preferences.json"))
		if err != nil {
			t.Fatal(err)
		}
		var stored map[string]any
		if err := json.Unmarshal(data, &stored); err != nil {
			t.Fatal(err)
		}
		if stored["runtimeChannel"] != "stable" || stored["clientChannel"] != "stable" {
			t.Fatalf("version %q: saved channels runtime=%v client=%v", tc.version, stored["runtimeChannel"], stored["clientChannel"])
		}
	}
}

func TestMigratePreferencesPreservesComponentOptOut(t *testing.T) {
	for _, key := range []string{"clientAutoUpdate", "runtimeAutoUpdate"} {
		stored := map[string]json.RawMessage{key: json.RawMessage("false"), "autoUpdate": json.RawMessage("true")}
		got := MigratePreferences(defaultPreferences(), stored)
		if got.AutoUpdate || got.ClientAutoUpdate || got.RuntimeAutoUpdate {
			t.Errorf("%s opt-out lost: %+v", key, got)
		}
	}
}

func TestAppLanguageSyncPreservesClientConfiguration(t *testing.T) {
	root := t.TempDir()
	m, err := newCLIInstaller(root)
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(root, "client.json")
	if err := os.WriteFile(path, []byte(`{"lang":"en","proxy_url":"http://synthetic.invalid","allow_lan":false}`), 0600); err != nil {
		t.Fatal(err)
	}
	for _, language := range []string{"zh", "en"} {
		p := m.Preferences()
		p.Language = language
		if err := m.SavePreferences(p); err != nil {
			t.Fatal(err)
		}
		if err := m.SyncCLILanguage(); err != nil {
			t.Fatal(err)
		}
		data, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		var got map[string]any
		if err := json.Unmarshal(data, &got); err != nil {
			t.Fatal(err)
		}
		if got["lang"] != language || got["proxy_url"] != "http://synthetic.invalid" || got["allow_lan"] != false {
			t.Fatalf("CLI configuration=%+v", got)
		}
	}
	broken := []byte(`{"lang":`)
	if err := os.WriteFile(path, broken, 0600); err != nil {
		t.Fatal(err)
	}
	if err := m.SyncCLILanguage(); err == nil {
		t.Fatal("malformed configuration must remain an error")
	}
	if got, err := os.ReadFile(path); err != nil || string(got) != string(broken) {
		t.Fatalf("malformed configuration changed: %q / %v", got, err)
	}
}

func TestDeprecatedPreferencesRemainReadable(t *testing.T) {
	for _, legacy := range []string{
		`{"autoUpdate":false,"closeBehavior":"quit","typography":{"uiScale":2},"updateChannel":"dev","updateInterval":"5m","autoDownload":true,"autoRestart":false,"autoConnect":false,"recordAgentActivity":true}`,
		`{"autoUpdate":false,"autoRuntime":false,"runtimeChannel":"dev","clientChannel":"dev","clientUpdateInterval":"30m","runtimeUpdateInterval":"5m","clientAutoUpdate":true,"runtimeAutoUpdate":true,"clientAutoRestart":false,"runtimeAutoRestart":false}`,
	} {
		p, err := loadPreferences([]byte(legacy))
		if err != nil {
			t.Fatal(err)
		}
		if !p.AutoRuntime || p.AutoUpdate || p.ClientAutoUpdate || p.RuntimeAutoUpdate ||
			p.ClientChannel != "stable" || p.RuntimeChannel != "stable" || p.CloseBehavior != "tray" ||
			p.ClientUpdateInterval != "1h" || p.RuntimeUpdateInterval != "1h" {
			t.Fatalf("retired fields altered the minimal policy: %+v", p)
		}
	}
}

func TestComponentCatalogHourlyThrottle(t *testing.T) {
	for _, kind := range []string{"catalog", "metadata"} {
		t.Run(kind, func(t *testing.T) {
			resetComponentCatalogCache()
			t.Cleanup(resetComponentCatalogCache)
			originalClock := componentCatalogNow
			t.Cleanup(func() { componentCatalogNow = originalClock })
			now := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
			componentCatalogNow = func() time.Time { return now }
			calls := 0
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
				calls++
				w.Header().Set("Content-Type", "application/json")
				w.Write([]byte(`[{"tag_name":"runtime-v2.0.0"}]`))
			}))
			defer server.Close()
			manager := &Manager{HTTPClient: server.Client()}
			check := func() {
				var out []struct {
					Tag string `json:"tag_name"`
				}
				if kind == "metadata" {
					var raw json.RawMessage
					if err := manager.componentMetadata(t.Context(), ReleaseInfo{component: "runtime"}, server.URL, &raw); err != nil {
						t.Fatal(err)
					}
					if err := json.Unmarshal(raw, &out); err != nil {
						t.Fatal(err)
					}
				} else if err := fetchOfficialComponentCatalog(context.Background(), server.Client(), server.URL, &out); err != nil {
					t.Fatal(err)
				}
				if len(out) != 1 || out[0].Tag != "runtime-v2.0.0" {
					t.Fatalf("catalog=%+v", out)
				}
			}
			check()
			now = now.Add(59*time.Minute + 59*time.Second)
			check()
			if calls != 1 {
				t.Fatalf("59m59s: calls=%d", calls)
			}
			now = now.Add(time.Second)
			check()
			if calls != 2 {
				t.Fatalf("60m: calls=%d", calls)
			}
		})
	}
}
