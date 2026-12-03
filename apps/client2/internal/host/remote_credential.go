//go:build linux || windows || (darwin && cgo)

package host

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
)

func remoteCredentialAccount(endpoint string) string {
	digest := sha256.Sum256([]byte(endpoint))
	return "remote-runtime:" + hex.EncodeToString(digest[:])
}

func (m *Manager) remoteStore(ctx context.Context) hostCredentialStore {
	if m.remoteCredentialStore != nil {
		return *m.remoteCredentialStore
	}
	return nativeRuntimeCredentialStore(ctx)
}

func (m *Manager) readRemoteToken(ctx context.Context, endpoint string) (*string, error) {
	store := m.remoteStore(ctx)
	value, err := store.readSlot(store.backends[0], "rsrs", remoteCredentialAccount(endpoint), false)
	if err != nil {
		return nil, errors.New("cannot read remote Runtime credential from OS Keyring")
	}
	return value, nil
}

func (m *Manager) replaceRemoteToken(ctx context.Context, endpoint string, previous, next *string) error {
	store := m.remoteStore(ctx)
	account := remoteCredentialAccount(endpoint)
	var err error
	if next == nil {
		if previous != nil {
			err = store.remove("rsrs", account, *previous)
		}
	} else {
		err = store.replace("rsrs", account, previous, *next)
	}
	if err != nil {
		return errors.New("cannot update remote Runtime credential in OS Keyring")
	}
	return nil
}
