//! Per-socket byte counters from `NETLINK_SOCK_DIAG` (T-201).
//!
//! §1.1's `net.egress` row says how much a connection moved, and a connection's own kernel
//! counters know that without packet capture: one `inet_diag` dump answers with every TCP
//! socket, and asking for `INET_DIAG_INFO` adds its `tcp_info`, where `tcpi_bytes_acked` is
//! what the peer acknowledged (bytes out) and `tcpi_bytes_received` is what arrived (bytes
//! in). Both are cumulative for the connection, so the last sample that saw a socket has its
//! final numbers. Reading them needs no privilege for the caller's own sockets.
//!
//! The dump is IPv4 only: `net.connect` and the sampler already read `/proc/net/tcp`, so an
//! IPv6 socket has no row to join and gains nothing here.

use std::collections::HashMap;
use std::io;

const NETLINK_SOCK_DIAG: i32 = 4;
const SOCK_DIAG_BY_FAMILY: u16 = 20;
const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const NLM_F_REQUEST: u16 = 1;
const NLM_F_DUMP: u16 = 0x300;
const INET_DIAG_INFO: u16 = 2;
/// `nlmsghdr`, `inet_diag_req_v2` and `inet_diag_msg` are fixed-size in the kernel ABI.
const NLMSG_HEADER: usize = 16;
const INET_DIAG_REQUEST: usize = 56;
const INET_DIAG_MSG: usize = 72;
/// `inode` sits at the end of `inet_diag_msg`.
const INET_DIAG_INODE: usize = 68;
/// Offsets inside `struct tcp_info` (linux/tcp.h), stable since Linux 4.6.
const TCPI_BYTES_ACKED: usize = 120;
const TCPI_BYTES_RECEIVED: usize = 128;
/// A dump of the local table answers in milliseconds; one that does not must not hold the
/// sampler's tick open.
const RECV_TIMEOUT: libc::timeval = libc::timeval {
    tv_sec: 0,
    tv_usec: 400_000,
};

/// What one connection moved, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SocketBytes {
    /// Bytes the peer acknowledged: what this side sent.
    pub out: u64,
    /// Bytes this side received.
    pub r#in: u64,
}

/// Every TCP socket's counters, keyed by socket inode.
///
/// A socket with no `INET_DIAG_INFO` (a kernel without it, or a state that keeps no
/// `tcp_info`) is absent from the map rather than present with zeros: the row then says the
/// connection was seen and its size unknown, not that it moved nothing.
pub fn tcp_bytes() -> io::Result<HashMap<u64, SocketBytes>> {
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            NETLINK_SOCK_DIAG,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = SocketGuard(fd);

    unsafe {
        libc::setsockopt(
            socket.0,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            &RECV_TIMEOUT as *const libc::timeval as *const libc::c_void,
            size_of::<libc::timeval>() as libc::socklen_t,
        );
    }
    let mut local: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    local.nl_family = libc::AF_NETLINK as u16;
    let bound = unsafe {
        libc::bind(
            socket.0,
            &local as *const libc::sockaddr_nl as *const libc::sockaddr,
            size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        )
    };
    if bound < 0 {
        return Err(io::Error::last_os_error());
    }

    let request = request();
    let sent = unsafe {
        libc::send(
            socket.0,
            request.as_ptr() as *const libc::c_void,
            request.len(),
            0,
        )
    };
    if sent < 0 {
        return Err(io::Error::last_os_error());
    }

    let mut counters = HashMap::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let read = unsafe {
            libc::recv(
                socket.0,
                buf.as_mut_ptr() as *mut libc::c_void,
                buf.len(),
                0,
            )
        };
        if read < 0 {
            // A timeout after rows arrived keeps what the dump gave; a timeout with nothing
            // is a real failure to answer.
            if counters.is_empty() {
                return Err(io::Error::last_os_error());
            }
            break;
        }
        if read == 0 {
            break;
        }
        if decode_datagram(&buf[..read as usize], &mut counters) {
            break;
        }
    }
    Ok(counters)
}

/// Decode one datagram's messages. Returns `true` when the dump ended (`NLMSG_DONE` or an
/// error the kernel reported for the request).
fn decode_datagram(datagram: &[u8], counters: &mut HashMap<u64, SocketBytes>) -> bool {
    let mut offset = 0;
    while offset + NLMSG_HEADER <= datagram.len() {
        let Some(header) = datagram.get(offset..offset + NLMSG_HEADER) else {
            return true;
        };
        let len = u32::from_ne_bytes(header[0..4].try_into().unwrap()) as usize;
        let kind = u16::from_ne_bytes(header[4..6].try_into().unwrap());
        if len < NLMSG_HEADER || offset + len > datagram.len() {
            return true;
        }
        match kind {
            NLMSG_DONE | NLMSG_ERROR => return true,
            SOCK_DIAG_BY_FAMILY => {
                if let Some(message) = datagram.get(offset + NLMSG_HEADER..offset + len) {
                    decode_socket(message, counters);
                }
            }
            _ => {}
        }
        offset += (len + 3) & !3;
    }
    false
}

/// One `inet_diag_msg` and its attributes: the socket's inode and, when the kernel sent it,
/// its `tcp_info` counters.
fn decode_socket(message: &[u8], counters: &mut HashMap<u64, SocketBytes>) {
    if message.len() < INET_DIAG_MSG {
        return;
    }
    let inode = u32::from_ne_bytes(
        message[INET_DIAG_INODE..INET_DIAG_INODE + 4]
            .try_into()
            .unwrap(),
    ) as u64;
    let mut offset = INET_DIAG_MSG;
    while offset + 4 <= message.len() {
        let len = u16::from_ne_bytes(message[offset..offset + 2].try_into().unwrap()) as usize;
        let kind = u16::from_ne_bytes(message[offset + 2..offset + 4].try_into().unwrap());
        if len < 4 || offset + len > message.len() {
            return;
        }
        let payload = &message[offset + 4..offset + len];
        if kind == INET_DIAG_INFO && payload.len() >= TCPI_BYTES_RECEIVED + 8 {
            let out = u64::from_ne_bytes(
                payload[TCPI_BYTES_ACKED..TCPI_BYTES_ACKED + 8]
                    .try_into()
                    .unwrap(),
            );
            let r#in = u64::from_ne_bytes(
                payload[TCPI_BYTES_RECEIVED..TCPI_BYTES_RECEIVED + 8]
                    .try_into()
                    .unwrap(),
            );
            counters.insert(inode, SocketBytes { out, r#in });
            return;
        }
        offset += (len + 3) & !3;
    }
}

/// `SOCK_DIAG_BY_FAMILY` for every IPv4 TCP state, asking for `tcp_info` on each socket.
fn request() -> Vec<u8> {
    let mut buf = vec![0u8; NLMSG_HEADER + INET_DIAG_REQUEST];
    let len = buf.len() as u32;
    buf[0..4].copy_from_slice(&len.to_ne_bytes());
    buf[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    buf[6..8].copy_from_slice(&(NLM_F_REQUEST | NLM_F_DUMP).to_ne_bytes());
    buf[8..12].copy_from_slice(&1u32.to_ne_bytes());
    buf[NLMSG_HEADER] = libc::AF_INET as u8;
    buf[NLMSG_HEADER + 1] = libc::IPPROTO_TCP as u8;
    // `idiag_ext` is a bitmask, one bit per `<< n >> - 1`: bit 1 asks for `INET_DIAG_INFO`.
    buf[NLMSG_HEADER + 2] = 1 << (INET_DIAG_INFO - 1);
    buf[NLMSG_HEADER + 4..NLMSG_HEADER + 8].copy_from_slice(&u32::MAX.to_ne_bytes());
    buf
}

/// Closes the netlink socket on every return path.
struct SocketGuard(libc::c_int);

impl Drop for SocketGuard {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.0);
        }
    }
}
