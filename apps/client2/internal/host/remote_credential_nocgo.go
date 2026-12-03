//go:build darwin && !cgo

package host

import (
	"context"
	"errors"
)

func (m *Manager) readRemoteToken(context.Context, string) (*string, error) {
	return nil, errors.New("remote Runtime credentials require macOS Keychain support (cgo)")
}

func (m *Manager) replaceRemoteToken(context.Context, string, *string, *string) error {
	return errors.New("remote Runtime credentials require macOS Keychain support (cgo)")
}
