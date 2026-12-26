package desktop

import (
	"path/filepath"
	"testing"
)

func TestPortableMemoryDialogJSONOnly(t *testing.T) {
	for _, kind := range []string{"import", "export"} {
		t.Run(kind, func(t *testing.T) {
			filter := memoryJSONFilter(kind)
			for name, want := range map[string]bool{
				"memories.json": true, "offline-library.json": true,
				"archive.rsrs-backup": false, "library.db": false, "share.txt": false,
			} {
				got, err := filepath.Match(filter, name)
				if err != nil || got != want {
					t.Errorf("%s filter %q accepts %q = %v, %v; want %v", kind, filter, name, got, err, want)
				}
			}
		})
	}
}

func TestRetiredSettingsBackupRoutesAreUnavailable(t *testing.T) {
	for _, route := range []string{"/api/preferences-export", "/api/preferences-import"} {
		if isBusinessActionRoute(route) {
			t.Errorf("retired route still admitted: %s", route)
		}
	}
}
