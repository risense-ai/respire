package desktop

import (
	"context"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"time"
)

var telemetryViews = strings.Fields("overview memories diary organize session-import models accounts injection grants settings updates operations diagnostics recall stats space-members quickpanel wizard")
var telemetryAction = regexp.MustCompile(`^(wizard|integration|model|account|feedback|runtime|update|lan|tray)[.][a-z0-9_.-]{1,48}$`)
var telemetryFrontendAction = regexp.MustCompile(`^(wizard[.](step[.][a-z_]+|completed|skipped)|feedback[.]open[.](manual|error_toast))$`)
var telemetryModel = regexp.MustCompile(`^[a-z0-9._-]{0,40}$`)
var telemetryUUID = regexp.MustCompile(`^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$`)

type telemetryView struct {
	Opens       int `json:"opens"`
	ValidVisits int `json:"validVisits"`
	DwellSec    int `json:"dwellSec"`
}

type telemetryBucket struct {
	Day     string                    `json:"day"`
	Views   map[string]*telemetryView `json:"views"`
	Actions map[string]int            `json:"actions"`
	Config  *telemetryConfig          `json:"config,omitempty"`
}

type telemetryStore struct {
	TelemetryID   string                      `json:"telemetryId"`
	ConfigSentDay string                      `json:"configSentDay"`
	Daily         map[string]*telemetryBucket `json:"daily"`
	Pending       map[string]*telemetryBucket `json:"pending"`
}

type telemetryHub struct {
	mu              sync.Mutex
	flushMu         sync.Mutex
	loaded          bool
	loadErr         error
	store           telemetryStore
	config          telemetryConfig
	scope           string
	switches        map[string]bool
	runtimeInstance string
	runtimePhases   map[string]int
	runtimeSeen     map[string]struct{}
	cancel          context.CancelFunc
	generation      uint64
}

func telemetryDay(now time.Time) string { return now.UTC().Format("2006-01-02") }
func telemetryPath(d *desktop) string   { return filepath.Join(d.m.Root, "telemetry-buckets.json") }

// The caller owns mu. Unreadable state remains unavailable until restart.
func (h *telemetryHub) initLocked(d *desktop) error {
	if h.loaded {
		return h.loadErr
	}
	h.loaded = true
	h.store = telemetryStore{Daily: map[string]*telemetryBucket{}, Pending: map[string]*telemetryBucket{}}
	if d.m == nil || d.m.Root == "" {
		h.loadErr = errors.New("telemetry root unavailable")
		return h.loadErr
	}
	if !d.m.Preferences().TelemetryEnabled {
		h.loaded = false
		return nil
	}
	data, err := os.ReadFile(telemetryPath(d))
	if err == nil {
		err = json.Unmarshal(data, &h.store)
		if err == nil && !telemetryUUID.MatchString(h.store.TelemetryID) {
			err = errors.New("invalid telemetry identity")
		}
	}
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		h.loadErr = err
		return err
	}
	if h.store.TelemetryID == "" {
		var id [16]byte
		if _, err = rand.Read(id[:]); err != nil {
			h.loadErr = err
			return err
		}
		id[6], id[8] = id[6]&15|64, id[8]&63|128
		h.store.TelemetryID = fmt.Sprintf("%x-%x-%x-%x-%x", id[:4], id[4:6], id[6:8], id[8:10], id[10:])
	}
	h.pruneLocked(time.Now())
	return nil
}

func (h *telemetryHub) pruneLocked(now time.Time) {
	oldest, today := telemetryDay(now.AddDate(0, 0, -13)), telemetryDay(now)
	for _, buckets := range []*map[string]*telemetryBucket{&h.store.Daily, &h.store.Pending} {
		if *buckets == nil {
			*buckets = map[string]*telemetryBucket{}
		}
		for day, bucket := range *buckets {
			parsed, err := time.Parse("2006-01-02", day)
			if err != nil || telemetryDay(parsed) != day || day < oldest || day > today || bucket == nil {
				delete(*buckets, day)
				continue
			}
			bucket.Day, bucket.Config = day, nil
			for name, v := range bucket.Views {
				if !telemetryKnownView(name) || v == nil {
					delete(bucket.Views, name)
					continue
				}
				v.Opens, v.ValidVisits, v.DwellSec = telemetryClamp(v.Opens, 864000), telemetryClamp(v.ValidVisits, 864000), telemetryClamp(v.DwellSec, 864000)
			}
			for name, count := range bucket.Actions {
				if !telemetryAction.MatchString(name) || count < 1 {
					delete(bucket.Actions, name)
				} else {
					bucket.Actions[name] = telemetryClamp(count, 100000)
				}
			}
		}
	}
}

func telemetryClamp(n, max int) int {
	if n < 0 {
		return 0
	}
	if n > max {
		return max
	}
	return n
}
func telemetryKnownView(name string) bool {
	for _, v := range telemetryViews {
		if name == v {
			return true
		}
	}
	return false
}
func telemetryGet(buckets map[string]*telemetryBucket, day string) *telemetryBucket {
	if buckets[day] == nil {
		buckets[day] = &telemetryBucket{Day: day}
	}
	b := buckets[day]
	if b.Views == nil {
		b.Views = map[string]*telemetryView{}
	}
	if b.Actions == nil {
		b.Actions = map[string]int{}
	}
	return b
}

func (h *telemetryHub) persistLocked(d *desktop) error {
	data, err := json.Marshal(h.store)
	if err != nil {
		return err
	}
	return writeAtomicFile(telemetryPath(d), data, 0600)
}

func (h *telemetryHub) event(d *desktop, kind, name string, dwell int, open bool) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.eventLocked(d, kind, name, dwell, open)
}

func (h *telemetryHub) eventLocked(d *desktop, kind, name string, dwell int, open bool) error {
	if d.m == nil || !d.m.Preferences().TelemetryEnabled {
		return nil
	}
	if err := h.initLocked(d); err != nil {
		return err
	}
	h.pruneLocked(time.Now())
	day := telemetryDay(time.Now())
	daily, pending := telemetryGet(h.store.Daily, day), telemetryGet(h.store.Pending, day)
	if kind == "action" {
		delta := telemetryClamp(daily.Actions[name]+1, 100000) - daily.Actions[name]
		daily.Actions[name] += delta
		if delta > 0 {
			pending.Actions[name] += delta
		}
		if len(pending.Actions) == 0 && len(pending.Views) == 0 {
			delete(h.store.Pending, day)
		}
	} else {
		if daily.Views[name] == nil {
			daily.Views[name] = &telemetryView{}
		}
		if pending.Views[name] == nil {
			pending.Views[name] = &telemetryView{}
		}
		a, b := daily.Views[name], pending.Views[name]
		if open && a.Opens < 864000 {
			a.Opens++
			b.Opens++
		}
		dwell = telemetryClamp(dwell, 3600)
		delta := telemetryClamp(a.DwellSec+dwell, 864000) - a.DwellSec
		a.DwellSec += delta
		b.DwellSec += delta
		if dwell >= 3 && a.ValidVisits < 864000 {
			a.ValidVisits++
			b.ValidVisits++
		}
	}
	return h.persistLocked(d)
}

func (h *telemetryHub) action(d *desktop, name string) {
	if !telemetryAction.MatchString(name) {
		return
	}
	if err := h.event(d, "action", name, 0, false); err != nil {
		log.Printf("telemetry action: %v", err)
	}
}

func (h *telemetryHub) disableAndPurge(d *desktop) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.cancel != nil {
		h.cancel()
		h.cancel = nil
	}
	h.generation++
	h.store = telemetryStore{}
	h.config = telemetryConfig{}
	h.scope = ""
	h.switches = nil
	h.runtimeInstance = ""
	h.runtimePhases = nil
	h.runtimeSeen = nil
	h.loaded, h.loadErr = false, nil
	if d.m != nil && d.m.Root != "" {
		if err := os.Remove(telemetryPath(d)); err != nil && !errors.Is(err, os.ErrNotExist) {
			h.loaded, h.loadErr = true, fmt.Errorf("telemetry purge: %w", err)
			return h.loadErr
		}
	}
	return nil
}

func classifyTelemetryErr(err error) string {
	if err == nil {
		return "other"
	}
	if errors.Is(err, context.Canceled) {
		return "canceled"
	}
	if errors.Is(err, context.DeadlineExceeded) {
		return "timeout"
	}
	var netErr net.Error
	if errors.As(err, &netErr) {
		if netErr.Timeout() {
			return "timeout"
		}
		return "network"
	}
	text := strings.ToLower(err.Error())
	for _, group := range []struct {
		class string
		words []string
	}{
		{"canceled", []string{"cancelled", "canceled"}},
		{"timeout", []string{"timeout", "timed out"}},
		{"cli_missing", []string{"cli missing", "cli not installed", "cli is not installed", "executable file not found"}},
		{"auth", []string{"unauthorized", "forbidden", "authentication", "401", "403"}},
		{"conflict", []string{"conflict", "busy", "409"}},
		{"network", []string{"connection refused", "connection reset", "no such host", "network"}},
	} {
		for _, word := range group.words {
			if strings.Contains(text, word) {
				return group.class
			}
		}
	}
	return "other"
}
