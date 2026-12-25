package desktop

import "testing"

func TestUIStreamHubDeduplicatesAndDebouncesDisconnect(t *testing.T) {
	var d desktop
	ch, unsub := d.uiHub.subscribe()
	defer unsub()

	if !d.uiHub.broadcast([]byte(`{"desktop":{"connected":true}}`)) {
		t.Fatal("expected first broadcast to publish")
	}
	if d.uiHub.broadcast([]byte(`{"desktop":{"connected":true}}`)) {
		t.Fatal("expected identical payload to be deduplicated")
	}
	select {
	case got := <-ch:
		if string(got) != `{"desktop":{"connected":true}}` {
			t.Fatalf("unexpected broadcast payload: %s", got)
		}
	default:
		t.Fatal("expected subscriber to receive broadcast")
	}

	if d.shouldDebounceDisconnect(true) {
		t.Fatal("connected state must never debounce")
	}
	if !d.shouldDebounceDisconnect(false) {
		t.Fatal("first transient disconnect after healthy state should debounce")
	}
	if d.shouldDebounceDisconnect(false) {
		t.Fatal("second consecutive disconnect should publish offline")
	}
}
