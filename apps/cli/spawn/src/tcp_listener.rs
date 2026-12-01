use std::io;
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_LISTEN,
    TCP_TABLE_OWNER_PID_LISTENER,
};
use windows_sys::Win32::Networking::WinSock::AF_INET;

/// Query the owning PID listening on an IPv4 TCP port without spawning `netstat`.
pub fn tcp_listener_pid_on(port: u16) -> io::Result<Option<u32>> {
    let mut size = 0u32;
    let mut words = Vec::<u32>::new();
    for _ in 0..4 {
        let ptr = if words.is_empty() {
            std::ptr::null_mut()
        } else {
            words.as_mut_ptr().cast()
        };
        // SAFETY: `ptr` is either null (size probe) or a 4-byte-aligned buffer of `size` bytes.
        let status = unsafe {
            GetExtendedTcpTable(
                ptr,
                &mut size,
                0,
                AF_INET as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER {
            let needed = usize::try_from(size)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "TCP table size overflow"))?;
            words.resize(needed.div_ceil(std::mem::size_of::<u32>()).max(1), 0);
            continue;
        }
        if status != NO_ERROR {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let buf_bytes = words.len() * std::mem::size_of::<u32>();
        let written = usize::try_from(size)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "TCP table size overflow"))?
            .min(buf_bytes);
        return parse_tcp_listener_table(&words[..written / std::mem::size_of::<u32>()], port);
    }
    Err(io::Error::other("TCP listener table size did not stabilize"))
}

fn parse_tcp_listener_table(words: &[u32], port: u16) -> io::Result<Option<u32>> {
    let buf_bytes = words.len() * std::mem::size_of::<u32>();
    let header_size = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    if buf_bytes < header_size {
        return Ok(None);
    }
    // SAFETY: `words` is 4-byte aligned and holds at least `dwNumEntries` bytes.
    let count = unsafe { (*words.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>()).dwNumEntries } as usize;
    let row_bytes = count
        .checked_mul(std::mem::size_of::<MIB_TCPROW_OWNER_PID>())
        .and_then(|n| header_size.checked_add(n))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "TCP table row count overflow"))?;
    if row_bytes > buf_bytes {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "truncated TCP listener table"));
    }
    // SAFETY: `table` starts at `header_size` and `count` rows fit inside `words`.
    let rows = unsafe {
        let base = words.as_ptr().cast::<u8>().add(header_size).cast::<MIB_TCPROW_OWNER_PID>();
        std::slice::from_raw_parts(base, count)
    };
    let loopback_addr = u32::from_ne_bytes([127, 0, 0, 1]);
    let mut wildcard_pid = None;
    for row in rows {
        if row.dwState == MIB_TCP_STATE_LISTEN as u32
            && u16::from_be(row.dwLocalPort as u16) == port
            && row.dwOwningPid != 0
        {
            if row.dwLocalAddr == loopback_addr {
                return Ok(Some(row.dwOwningPid));
            }
            if row.dwLocalAddr == 0 {
                wildcard_pid.get_or_insert(row.dwOwningPid);
            }
        }
    }
    Ok(wildcard_pid)
}

#[cfg(test)]
mod tests {
    use super::{parse_tcp_listener_table, tcp_listener_pid_on};
    use std::io;
    use std::net::TcpListener;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        MIB_TCPROW_OWNER_PID, MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_LISTEN,
    };

    #[test]
    fn resolves_bound_loopback_listener_pid() -> io::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        assert_eq!(tcp_listener_pid_on(port)?, Some(std::process::id()));
        drop(listener);
        assert_eq!(tcp_listener_pid_on(port)?, None);
        Ok(())
    }

    #[test]
    fn rejects_truncated_and_overflow_tables() {
        let truncated = [1u32];
        let err = parse_tcp_listener_table(&truncated, 15169).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        let overflow = [u32::MAX];
        let err = parse_tcp_listener_table(&overflow, 15169).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn skips_non_listen_and_zero_pid_rows() -> io::Result<()> {
        let row_words = std::mem::size_of::<MIB_TCPROW_OWNER_PID>() / std::mem::size_of::<u32>();
        let mut words = vec![0u32; 1 + row_words * 3];
        words[0] = 3;
        let base = unsafe { words.as_mut_ptr().add(1).cast::<MIB_TCPROW_OWNER_PID>() };
        unsafe {
            *base.add(0) = MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_ESTAB as u32,
                dwLocalAddr: 0,
                dwLocalPort: u32::from(15169u16.to_be()),
                dwRemoteAddr: 0,
                dwRemotePort: 0,
                dwOwningPid: 111,
            };
            *base.add(1) = MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_LISTEN as u32,
                dwLocalAddr: 0,
                dwLocalPort: u32::from(15169u16.to_be()),
                dwRemoteAddr: 0,
                dwRemotePort: 0,
                dwOwningPid: 0,
            };
            *base.add(2) = MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_LISTEN as u32,
                dwLocalAddr: 0,
                dwLocalPort: u32::from(15169u16.to_be()),
                dwRemoteAddr: 0,
                dwRemotePort: 0,
                dwOwningPid: 4242,
            };
        }
        assert_eq!(parse_tcp_listener_table(&words, 15169)?, Some(4242));
        Ok(())
    }

    #[test]
    fn prefers_loopback_over_wildcard_and_ignores_other_interfaces() -> io::Result<()> {
        let row_words = std::mem::size_of::<MIB_TCPROW_OWNER_PID>() / std::mem::size_of::<u32>();
        let mut words = vec![0u32; 1 + row_words * 3];
        words[0] = 3;
        let base = unsafe { words.as_mut_ptr().add(1).cast::<MIB_TCPROW_OWNER_PID>() };
        unsafe {
            *base.add(0) = MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_LISTEN as u32,
                dwLocalAddr: u32::from_ne_bytes([192, 168, 1, 5]),
                dwLocalPort: u32::from(15169u16.to_be()),
                dwRemoteAddr: 0,
                dwRemotePort: 0,
                dwOwningPid: 1001,
            };
            *base.add(1) = MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_LISTEN as u32,
                dwLocalAddr: 0,
                dwLocalPort: u32::from(15169u16.to_be()),
                dwRemoteAddr: 0,
                dwRemotePort: 0,
                dwOwningPid: 1002,
            };
            *base.add(2) = MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_LISTEN as u32,
                dwLocalAddr: u32::from_ne_bytes([127, 0, 0, 1]),
                dwLocalPort: u32::from(15169u16.to_be()),
                dwRemoteAddr: 0,
                dwRemotePort: 0,
                dwOwningPid: 1003,
            };
        }
        assert_eq!(parse_tcp_listener_table(&words, 15169)?, Some(1003));
        words[0] = 2;
        assert_eq!(parse_tcp_listener_table(&words, 15169)?, Some(1002));
        words[0] = 1;
        assert_eq!(parse_tcp_listener_table(&words, 15169)?, None);
        Ok(())
    }
}
