package main

import (
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"
	"unicode/utf8"
)

const maxClientConfigBytes int64 = 1 << 20

func DefaultDataDir() (string, error) {
	if dir := strings.TrimSpace(os.Getenv("RSRS_DATA_DIR")); dir != "" {
		return dir, nil
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(home, ".rsrs"), nil
}

func PersistMirrorPreference(dataDir, mirrorPrefix string, allowInsecureLocal bool) error {
	dataDir = strings.TrimSpace(dataDir)
	if dataDir == "" {
		return errors.New("empty data dir")
	}
	normalized := strings.TrimRight(strings.TrimSpace(mirrorPrefix), "/") + "/"
	if err := validateEndpointURL(normalized, allowInsecureLocal); err != nil {
		return err
	}

	clientPath := filepath.Join(dataDir, "client.json")
	fields := map[string]json.RawMessage{}

	if info, err := os.Lstat(clientPath); err == nil {
		if info.Mode()&os.ModeSymlink != 0 {
			return errors.New("refusing to write client.json symlink")
		}
		f, oerr := os.Open(clientPath)
		if oerr != nil {
			return oerr
		}
		raw, rerr := io.ReadAll(io.LimitReader(f, maxClientConfigBytes+1))
		_ = f.Close()
		if rerr != nil {
			return rerr
		}
		if int64(len(raw)) > maxClientConfigBytes {
			return errors.New("client.json exceeds size limit")
		}
		if !utf8.Valid(raw) {
			return errors.New("client.json is not valid UTF-8")
		}
		if err := json.Unmarshal(raw, &fields); err != nil || fields == nil {
			return errors.New("client.json must be a JSON object")
		}
	} else if !errors.Is(err, os.ErrNotExist) {
		return err
	} else if err := os.MkdirAll(dataDir, 0700); err != nil {
		return err
	}

	encoded, err := json.Marshal(normalized)
	if err != nil {
		return err
	}
	fields["github_mirror"] = json.RawMessage(encoded)
	out, err := json.MarshalIndent(fields, "", "  ")
	if err != nil {
		return err
	}
	out = append(out, '\n')
	if int64(len(out)) > maxClientConfigBytes {
		return errors.New("client.json serialized output exceeds size limit")
	}
	return writeFileAtomic(clientPath, out, 0600)
}
