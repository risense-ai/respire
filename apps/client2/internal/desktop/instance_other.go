//go:build !windows

package desktop

func acquireInstanceControl(_ string, _ func()) (func(), error) {
	return func() {}, nil
}
