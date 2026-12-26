package host

import (
	"encoding/json"
	"reflect"
	"testing"
)

func buildArgs(t *testing.T, name string, raw string) []string {
	t.Helper()
	spec, ok := operationSpec(name)
	if !ok {
		t.Fatalf("operation %q is not allowlisted", name)
	}
	args, err := spec.build(json.RawMessage(raw))
	if err != nil {
		t.Fatalf("build(%s, %s) failed: %v", name, raw, err)
	}
	return args
}

func buildArgsErr(t *testing.T, name string, raw string) error {
	t.Helper()
	spec, ok := operationSpec(name)
	if !ok {
		t.Fatalf("operation %q is not allowlisted", name)
	}
	args, err := spec.build(json.RawMessage(raw))
	if err == nil {
		t.Fatalf("build(%s, %s) must fail, got argv %v", name, raw, args)
	}
	return err
}

func TestMemorySearchUsesLocalRecallWithoutMode(t *testing.T) {
	args := buildArgs(t, "memory_search", `{"query":"needle","titles":true,"limit":20}`)
	want := []string{"recall", "--limit=20", "--titles", "--", "needle"}
	if !reflect.DeepEqual(args, want) {
		t.Fatalf("recall argv = %v, want %v", args, want)
	}
	for _, mode := range []string{"fast", "quality"} {
		buildArgsErr(t, "memory_search", `{"query":"needle","mode":"`+mode+`"}`)
	}
}

func TestRetiredDesktopToolsAreNotAllowlisted(t *testing.T) {
	manager := &Manager{}
	for _, name := range []string{
		"book_material", "portrait_material", "memory_material",
		"grant_list", "grant_create", "grant_revoke",
		"organize_suggestions", "organize_duplicates", "organize_audit",
		"organize_plan", "organize_classify", "organize_resort_preview", "organize_counter",
		"session_import_targets", "session_import_preview", "session_import_apply",
	} {
		if _, ok := operationSpec(name); ok {
			t.Errorf("retired desktop operation %q is still allowlisted", name)
			continue
		}
		if _, err := manager.Submit(name, "desktop-11111111-1111-4111-8111-111111111111", json.RawMessage(`{}`), true, ""); err == nil {
			t.Errorf("retired desktop operation %q was accepted", name)
		}
	}
}

func TestMemoryUndoKeepsResortApply(t *testing.T) {
	specJSON := `{"ops":[{"id":"note-1","parent":"root-1"}]}`
	payload, err := json.Marshal(map[string]string{"spec": specJSON})
	if err != nil {
		t.Fatal(err)
	}
	args := buildArgs(t, "organize_resort_apply", string(payload))
	want := []string{"resort", "--go", "--spec=" + specJSON}
	if !reflect.DeepEqual(args, want) {
		t.Fatalf("undo argv = %v, want %v", args, want)
	}
	if spec, _ := operationSpec("organize_resort_apply"); !spec.write {
		t.Fatal("memory undo must remain a confirmed write operation")
	}
}
