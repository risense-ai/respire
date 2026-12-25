package desktop

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"
)

func TestUIStreamRejectsBufferedResponseWriter(t *testing.T) {
	var d desktop
	// Keep a regression from starting a live snapshot loop or hanging the test.
	d.uiHub.running = true
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	rec := httptest.NewRecorder()
	// ResponseRecorder exposes Flush but cannot set streaming write deadlines,
	// matching the unsupported capability of the buffered WebView2 AssetServer.
	if !d.uiStreamRoute(rec, httptest.NewRequest(http.MethodGet, "/api/ui-stream", nil).WithContext(ctx)) {
		t.Fatal("UI stream route was not handled")
	}
	if rec.Code != http.StatusNotImplemented || d.uiHub.hasSubscribers() || d.uiHub.wake != nil {
		t.Fatalf("unsupported stream must fail before subscribing: status=%d", rec.Code)
	}
}

type failingStreamWriter struct {
	*httptest.ResponseRecorder
	deadlines []time.Time
	flushes   int
}

func (w *failingStreamWriter) SetWriteDeadline(deadline time.Time) error {
	w.deadlines = append(w.deadlines, deadline)
	return nil
}

func (w *failingStreamWriter) FlushError() error {
	w.flushes++
	return errors.New("stream closed")
}

func TestUIStreamStopsOnFlushErrorAndClearsDeadline(t *testing.T) {
	var d desktop
	d.uiHub.running = true
	d.uiHub.lastJSON = `{"test":true}`
	w := &failingStreamWriter{ResponseRecorder: httptest.NewRecorder()}
	if !d.uiStreamRoute(w, httptest.NewRequest(http.MethodGet, "/api/ui-stream", nil)) {
		t.Fatal("stream route was not handled")
	}
	if w.flushes != 1 || w.Body.String() != "event: ui-state\ndata: {\"test\":true}\n\n" {
		t.Fatalf("unexpected frame or flush count: %q %d", w.Body.String(), w.flushes)
	}
	if len(w.deadlines) != 2 || time.Until(w.deadlines[0]) < 23*time.Hour || !w.deadlines[1].IsZero() || d.uiHub.hasSubscribers() {
		t.Fatalf("stream deadline or subscriber was not cleaned up: %v", w.deadlines)
	}
}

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
