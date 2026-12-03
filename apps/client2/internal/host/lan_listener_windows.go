//go:build windows

package host

import (
	"encoding/binary"
	"errors"
	"fmt"
	"net"
	"unsafe"

	"golang.org/x/sys/windows"
)

var getLanTCPTable = windows.NewLazySystemDLL("iphlpapi.dll").NewProc("GetExtendedTcpTable")

func verifyLanListenerPID(pid uint32, port uint64) error {
	table, err := readLanTCPTable(3)
	if err != nil {
		return err
	}
	var loopback, wildcard []uint32
	for index := uint32(0); index < table[0]; index++ {
		// MIB_TCPROW_OWNER_PID contains six DWORDs after the table count.
		row := table[1+int(index)*6 : 1+(int(index)+1)*6]
		if row[0] != 2 || lanTCPPort(row[2]) != port {
			continue
		}
		switch row[1] {
		case 0x0100007f:
			loopback = append(loopback, row[5])
		case 0:
			wildcard = append(wildcard, row[5])
		}
	}
	listeners := loopback
	if len(listeners) == 0 {
		listeners = wildcard
	}
	if len(listeners) == 0 {
		return errors.New("No local Runtime TCP listener")
	}
	for _, owner := range listeners {
		if owner != pid || owner == 0 {
			return errors.New("Local Runtime TCP listener belongs to another process")
		}
	}
	return nil
}

func verifyLanConnectionPID(pid uint32, connection net.Conn) error {
	table, err := readLanTCPTable(5)
	if err != nil {
		return err
	}
	local := connection.RemoteAddr().(*net.TCPAddr)
	remote := connection.LocalAddr().(*net.TCPAddr)
	found := false
	for index := uint32(0); index < table[0]; index++ {
		row := table[1+int(index)*6 : 1+(int(index)+1)*6]
		if row[0] != 5 || row[1] != binary.LittleEndian.Uint32(local.IP.To4()) ||
			lanTCPPort(row[2]) != uint64(local.Port) || row[3] != binary.LittleEndian.Uint32(remote.IP.To4()) ||
			lanTCPPort(row[4]) != uint64(remote.Port) {
			continue
		}
		if row[5] != pid || pid == 0 {
			return errors.New("Connected Runtime TCP socket belongs to another process")
		}
		found = true
	}
	if !found {
		return errors.New("Cannot verify the connected Runtime TCP socket")
	}
	return nil
}

func lanTCPPort(value uint32) uint64 {
	return uint64((value&0xff)<<8 | (value>>8)&0xff)
}

func readLanTCPTable(class uintptr) ([]uint32, error) {
	var size uint32
	var table []uint32
	for {
		var pointer unsafe.Pointer
		if len(table) != 0 {
			pointer = unsafe.Pointer(&table[0])
		}
		status, _, _ := getLanTCPTable.Call(uintptr(pointer), uintptr(unsafe.Pointer(&size)), 0, 2, class, 0)
		if status == uintptr(windows.ERROR_INSUFFICIENT_BUFFER) {
			table = make([]uint32, (uint64(size)+3)/4)
			continue
		}
		if status != 0 {
			return nil, fmt.Errorf("Cannot read TCP sockets: %w", windows.Errno(status))
		}
		break
	}
	if size < 4 || uint64(size) > uint64(len(table))*4 || uint64(table[0])*24+4 > uint64(size) {
		return nil, errors.New("Invalid TCP socket table")
	}
	return table, nil
}
