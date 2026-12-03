//go:build linux

package host

import (
	"bufio"
	"encoding/binary"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
)

func verifyLanListenerPID(pid uint32, port uint64) error {
	var loopback, wildcard []string
	for _, path := range []string{"/proc/net/tcp", "/proc/net/tcp6"} {
		file, err := os.Open(path)
		if err != nil {
			return fmt.Errorf("Cannot read TCP listeners: %w", err)
		}
		scanner := bufio.NewScanner(file)
		scanner.Scan() // Skip the kernel table header.
		for scanner.Scan() {
			fields := strings.Fields(scanner.Text())
			if len(fields) < 10 {
				file.Close()
				return errors.New("Invalid TCP listener table")
			}
			if fields[3] != "0A" {
				continue
			}
			address, rawPort, ok := strings.Cut(fields[1], ":")
			localPort, err := strconv.ParseUint(rawPort, 16, 16)
			if !ok || err != nil {
				file.Close()
				return errors.New("Invalid TCP listener address")
			}
			if localPort != port {
				continue
			}
			if len(address) != 8 && len(address) != 32 {
				file.Close()
				return errors.New("Invalid TCP listener address")
			}
			ip := make(net.IP, len(address)/2)
			for offset := 0; offset < len(address); offset += 8 {
				word, err := strconv.ParseUint(address[offset:offset+8], 16, 32)
				if err != nil {
					file.Close()
					return fmt.Errorf("Invalid TCP listener address: %w", err)
				}
				binary.NativeEndian.PutUint32(ip[offset/2:], uint32(word))
			}
			if ip.Equal(net.IPv4(127, 0, 0, 1)) {
				loopback = append(loopback, fields[9])
			} else if ip.IsUnspecified() {
				wildcard = append(wildcard, fields[9])
			}
		}
		err = scanner.Err()
		file.Close()
		if err != nil {
			return fmt.Errorf("Cannot read TCP listeners: %w", err)
		}
	}
	listeners := loopback
	if len(listeners) == 0 {
		listeners = wildcard
	}
	if len(listeners) == 0 {
		return errors.New("No local Runtime TCP listener")
	}
	return verifyLanSocketInodes(pid, listeners)
}

func verifyLanConnectionPID(pid uint32, connection net.Conn) error {
	var inodes []string
	for _, path := range []string{"/proc/net/tcp", "/proc/net/tcp6"} {
		file, err := os.Open(path)
		if err != nil {
			return fmt.Errorf("Cannot read TCP connections: %w", err)
		}
		ipv6 := strings.HasSuffix(path, "6")
		local := lanProcEndpoint(connection.RemoteAddr().(*net.TCPAddr), ipv6)
		remote := lanProcEndpoint(connection.LocalAddr().(*net.TCPAddr), ipv6)
		scanner := bufio.NewScanner(file)
		scanner.Scan()
		for scanner.Scan() {
			fields := strings.Fields(scanner.Text())
			if len(fields) < 10 {
				file.Close()
				return errors.New("Invalid TCP connection table")
			}
			if fields[3] == "01" && fields[1] == local && fields[2] == remote {
				inodes = append(inodes, fields[9])
			}
		}
		err = scanner.Err()
		file.Close()
		if err != nil {
			return fmt.Errorf("Cannot read TCP connections: %w", err)
		}
	}
	if len(inodes) == 0 {
		return errors.New("Cannot verify the connected Runtime TCP socket")
	}
	return verifyLanSocketInodes(pid, inodes)
}

func lanProcEndpoint(address *net.TCPAddr, ipv6 bool) string {
	ip := address.IP.To4()
	if ipv6 {
		ip = address.IP.To16()
	}
	var encoded strings.Builder
	for offset := 0; offset < len(ip); offset += 4 {
		fmt.Fprintf(&encoded, "%08X", binary.NativeEndian.Uint32(ip[offset:offset+4]))
	}
	fmt.Fprintf(&encoded, ":%04X", address.Port)
	return encoded.String()
}

func verifyLanSocketInodes(pid uint32, inodes []string) error {
	directory := fmt.Sprintf("/proc/%d/fd", pid)
	entries, err := os.ReadDir(directory)
	if err != nil {
		return fmt.Errorf("Cannot inspect Runtime sockets: %w", err)
	}
	owned := make(map[string]bool)
	for _, entry := range entries {
		target, err := os.Readlink(filepath.Join(directory, entry.Name()))
		if errors.Is(err, os.ErrNotExist) {
			continue // Descriptors can close while the process is inspected.
		}
		if err != nil {
			return fmt.Errorf("Cannot inspect Runtime socket: %w", err)
		}
		owned[target] = true
	}
	for _, inode := range inodes {
		if !owned["socket:["+inode+"]"] {
			return errors.New("Local Runtime TCP socket belongs to another process")
		}
	}
	return nil
}
