//go:build darwin

package host

import (
	"errors"
	"fmt"
	"net"
	"os/exec"
	"strconv"
	"strings"
)

func verifyLanListenerPID(pid uint32, port uint64) error {
	output, err := exec.Command("/usr/sbin/lsof", "-nP", "-iTCP:"+strconv.FormatUint(port, 10), "-sTCP:LISTEN", "-F", "pn").Output()
	if err != nil {
		return fmt.Errorf("Cannot read TCP listeners: %w", err)
	}
	var loopback, wildcard []uint32
	var owner uint64
	for _, line := range strings.Split(string(output), "\n") {
		if line == "" {
			continue
		}
		switch line[0] {
		case 'p':
			owner, err = strconv.ParseUint(line[1:], 10, 32)
			if err != nil || owner == 0 {
				return errors.New("Invalid TCP listener process")
			}
		case 'n':
			if owner == 0 {
				return errors.New("Missing TCP listener process")
			}
			endpoint := line[1:]
			separator := strings.LastIndexByte(endpoint, ':')
			if separator < 0 || endpoint[separator+1:] != strconv.FormatUint(port, 10) {
				return errors.New("Invalid TCP listener address")
			}
			switch endpoint[:separator] {
			case "127.0.0.1", "[::ffff:127.0.0.1]":
				loopback = append(loopback, uint32(owner))
			case "*", "0.0.0.0", "[::]":
				wildcard = append(wildcard, uint32(owner))
			}
		}
	}
	listeners := loopback
	if len(listeners) == 0 {
		listeners = wildcard
	}
	if len(listeners) == 0 {
		return errors.New("No local Runtime TCP listener")
	}
	for _, listener := range listeners {
		if listener != pid {
			return errors.New("Local Runtime TCP listener belongs to another process")
		}
	}
	return nil
}

func verifyLanConnectionPID(pid uint32, connection net.Conn) error {
	local := connection.RemoteAddr().(*net.TCPAddr)
	remote := connection.LocalAddr().(*net.TCPAddr)
	output, err := exec.Command("/usr/sbin/lsof", "-nP", "-a", "-p", strconv.FormatUint(uint64(pid), 10),
		"-iTCP:"+strconv.Itoa(local.Port), "-sTCP:ESTABLISHED", "-F", "pn").Output()
	if err != nil {
		return fmt.Errorf("Cannot read Runtime TCP connections: %w", err)
	}
	for _, line := range strings.Split(string(output), "\n") {
		if !strings.HasPrefix(line, "n") {
			continue
		}
		server, client, ok := strings.Cut(line[1:], "->")
		if ok && lanTCPAddressMatches(server, local) && lanTCPAddressMatches(client, remote) {
			return nil
		}
	}
	return errors.New("Cannot verify the connected Runtime TCP socket")
}

func lanTCPAddressMatches(endpoint string, address *net.TCPAddr) bool {
	host, port, err := net.SplitHostPort(endpoint)
	return err == nil && port == strconv.Itoa(address.Port) && net.ParseIP(host).Equal(address.IP)
}
