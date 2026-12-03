package host

import (
	"errors"
	"slices"
)

type hostCredentialStore struct {
	backends []string
	read     func(backend, service, account string) (*string, error)
	preserve func(service, account, value string) error
	replace  func(service, account string, expected *string, value string) error
	remove   func(service, account, expected string) error
}

func (s hostCredentialStore) supports(name string) bool {
	return slices.Contains(s.backends, name)
}

func (s hostCredentialStore) readSlot(backend, service, account string, emptyOK bool) (*string, error) {
	if backend != "" {
		if !s.supports(backend) {
			return nil, errors.New("Unsupported Runtime credential backend")
		}
		return s.read(backend, service, account)
	}
	// Match the historical CLI's lookup order for credentials with no recorded backend.
	for _, candidate := range s.backends {
		value, err := s.read(candidate, service, account)
		if err != nil || value != nil && (emptyOK || *value != "") {
			return value, err
		}
	}
	return nil, nil
}
