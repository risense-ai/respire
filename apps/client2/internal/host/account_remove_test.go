package host

import (
	"encoding/json"
	"os"
	"testing"
)

func TestAccountRemovalUsesGuardedProfileRemoval(t *testing.T) {
	spec, ok := operationSpec("account_remove")
	if !ok || !spec.host || !spec.write {
		t.Fatal("account removal must be a confirmed host operation")
	}
	const id = "desktop-a463ac20-7783-4077-a62f-e931d6b58466"
	for _, name := range []string{"main", "../escape", ""} {
		t.Run(name, func(t *testing.T) {
			root := t.TempDir()
			m := &Manager{DataRoot: root, jobs: map[string]*Operation{
				id: {ID: id, Name: "account_remove", State: "running"},
			}}
			raw, err := json.Marshal(map[string]string{"name": name})
			if err != nil {
				t.Fatal(err)
			}
			m.runOperation(spec, []string{name}, "", id, "account_remove", raw)
			job := m.jobs[id]
			if job.State != "failed" || job.Error == "" {
				t.Fatalf("unsafe profile was admitted: %+v", job)
			}
			entries, err := os.ReadDir(root)
			if err != nil || len(entries) != 0 {
				t.Fatalf("rejected removal touched the profile: %v, %v", entries, err)
			}
		})
	}
}
