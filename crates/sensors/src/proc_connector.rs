//! Linux proc connector: fork/exec/exit notifications over netlink.
//!
//! Subscribing to `CN_IDX_PROC` needs `CAP_NET_ADMIN`, so an unprivileged daemon gets
//! `EPERM` here and `SensorProcess` falls back to polling procfs. Everything in this file is
//! best-effort: `open` reports the kernel's error instead of guessing, and `drain` never
//! blocks.

use std::io;
use std::mem;

/// Connector group carrying process events (`CN_IDX_PROC`).
const CN_IDX_PROC: u32 = 1;
/// Process-event version (`CN_VAL_PROC`).
const CN_VAL_PROC: u32 = 1;
/// `PROC_CN_MCAST_LISTEN`: start delivering events to this socket.
const PROC_CN_MCAST_LISTEN: u32 = 1;

/// `struct nlmsghdr`.
#[repr(C)]
#[derive(Clone, Copy)]
struct NlMsgHdr {
    len: u32,
    ty: u16,
    flags: u16,
    seq: u32,
    pid: u32,
}

/// `struct cn_msg`.
#[repr(C)]
#[derive(Clone, Copy)]
struct CnMsgHdr {
    idx: u32,
    val: u32,
    seq: u32,
    ack: u32,
    len: u16,
    flags: u16,
}

/// The control message that subscribes this socket to process events.
#[repr(C)]
struct SubscribeMsg {
    nl: NlMsgHdr,
    cn: CnMsgHdr,
    op: u32,
}

/// What a proc-connector notification says happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcEventKind {
    Fork,
    Exec,
    Exit,
}

/// One decoded proc-connector notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcNotification {
    pub kind: ProcEventKind,
    /// The process the kernel is reporting on.
    pub pid: u32,
    /// Parent pid, which only the exec record carries.
    pub ppid: u32,
}

/// A subscribed proc-connector socket.
#[derive(Debug)]
pub struct ProcConnector {
    fd: libc::c_int,
}

impl ProcConnector {
    /// Open a netlink socket and subscribe to process events.
    ///
    /// Fails with `EPERM` for an unprivileged process, which is the normal case for the
    /// user-level daemon; callers are expected to fall back to polling.
    pub fn open() -> io::Result<Self> {
        // SAFETY: `socket`/`bind`/`sendto` are called with fully initialised `repr(C)`
        // values whose sizes match the kernel's expectations; the fd is closed on every
        // error path and in `Drop`.
        unsafe {
            let fd = libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
                libc::NETLINK_CONNECTOR,
            );
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }

            let mut local: libc::sockaddr_nl = mem::zeroed();
            local.nl_family = libc::AF_NETLINK as libc::sa_family_t;
            local.nl_pid = 0; // let the kernel assign a port id
            local.nl_groups = CN_IDX_PROC;
            if libc::bind(
                fd,
                &local as *const libc::sockaddr_nl as *const libc::sockaddr,
                mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            ) < 0
            {
                let error = io::Error::last_os_error();
                libc::close(fd);
                return Err(error);
            }

            let message = SubscribeMsg {
                nl: NlMsgHdr {
                    len: mem::size_of::<SubscribeMsg>() as u32,
                    ty: libc::NLMSG_DONE as u16,
                    flags: 0,
                    seq: 0,
                    pid: 0,
                },
                cn: CnMsgHdr {
                    idx: CN_IDX_PROC,
                    val: CN_VAL_PROC,
                    seq: 0,
                    // Ask for an acknowledgement: a refused subscription must be reported,
                    // not silently ignored.
                    ack: 1,
                    len: 4,
                    flags: 0,
                },
                op: PROC_CN_MCAST_LISTEN,
            };
            let mut kernel: libc::sockaddr_nl = mem::zeroed();
            kernel.nl_family = libc::AF_NETLINK as libc::sa_family_t;
            let sent = libc::sendto(
                fd,
                &message as *const SubscribeMsg as *const libc::c_void,
                mem::size_of::<SubscribeMsg>(),
                0,
                &kernel as *const libc::sockaddr_nl as *const libc::sockaddr,
                mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            );
            if sent < 0 {
                let error = io::Error::last_os_error();
                libc::close(fd);
                return Err(error);
            }

            // Wait briefly for the kernel's answer to the subscribe request. Without this
            // check an unprivileged caller gets a successful `sendto` and never a single
            // event, which would look like a quiet machine.
            let timeout = libc::timeval {
                tv_sec: 0,
                tv_usec: 200_000,
            };
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                &timeout as *const libc::timeval as *const libc::c_void,
                mem::size_of::<libc::timeval>() as libc::socklen_t,
            );
            let mut reply = [0u8; 512];
            let read = libc::recv(fd, reply.as_mut_ptr() as *mut libc::c_void, reply.len(), 0);
            if read > 0 {
                // NLMSG_ERROR carries a negative errno in the first 4 bytes after its header.
                if read_u16(&reply[..read as usize], 4) == Some(libc::NLMSG_ERROR as u16) {
                    if let Some(code) = read_i32(&reply[..read as usize], 16) {
                        if code != 0 {
                            let error = io::Error::from_raw_os_error(-code);
                            libc::close(fd);
                            return Err(error);
                        }
                    }
                }
            }

            Ok(Self { fd })
        }
    }

    /// Read every pending notification without blocking.
    pub fn drain(&mut self) -> Vec<ProcNotification> {
        let mut notifications = Vec::new();
        let mut buffer = [0u8; 8192];

        loop {
            // SAFETY: `buffer` is owned and `recv` is told its exact length.
            let read = unsafe {
                libc::recv(
                    self.fd,
                    buffer.as_mut_ptr() as *mut libc::c_void,
                    buffer.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if read <= 0 {
                break;
            }
            notifications.extend(parse_messages(&buffer[..read as usize]));
        }

        notifications
    }
}

impl Drop for ProcConnector {
    fn drop(&mut self) {
        // SAFETY: the fd was created by `socket` in `open` and is closed exactly once.
        unsafe { libc::close(self.fd) };
    }
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    bytes
        .get(at..at + 2)
        .map(|b| u16::from_ne_bytes([b[0], b[1]]))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_i32(bytes: &[u8], at: usize) -> Option<i32> {
    read_u32(bytes, at).map(|value| value as i32)
}

/// Decode the netlink messages in one datagram.
///
/// Layout: `nlmsghdr` ‖ `cn_msg` ‖ `proc_event` (`what`, `cpu`, `timestamp_ns`, then the
/// per-event union: fork sends parent then child, exec and exit send only themselves).
fn parse_messages(buffer: &[u8]) -> Vec<ProcNotification> {
    let nl_header = mem::size_of::<NlMsgHdr>();
    let cn_header = mem::size_of::<CnMsgHdr>();
    let payload = nl_header + cn_header;
    let mut notifications = Vec::new();
    let mut offset = 0;

    while offset + payload + 4 <= buffer.len() {
        let length = match read_u32(buffer, offset) {
            Some(length) => length as usize,
            None => break,
        };
        if length == 0 {
            break;
        }

        if read_u16(buffer, offset + 4) == Some(libc::NLMSG_DONE as u16) {
            // `proc_event` is `what` (4) + `cpu` (4) + `timestamp_ns` (8), so the union
            // starts 16 bytes into the payload. Fork and exec records put the child pid at
            // +0 and the parent pid at +8; the exit record has exit_code there instead.
            if let Some(what) = read_u32(buffer, offset + payload) {
                let data = offset + payload + 16;
                // Fork sends `parent {pid, tgid}` then `child {pid, tgid}`; exec and exit send
                // only their own `{pid, tgid}`, so their parent is unknown here.
                let own_pid = read_u32(buffer, data);
                // The parent's thread id is at +0 and its thread-group id at +4; procfs
                // semantics for a parent are the tgid, which is what a `ppid` means.
                let parent_tgid = read_u32(buffer, data + 4);
                let child_pid = read_u32(buffer, data + 8);
                let entry = match what {
                    0x1 => child_pid.map(|pid| ProcNotification {
                        kind: ProcEventKind::Fork,
                        pid,
                        ppid: parent_tgid.unwrap_or(0),
                    }),
                    0x2 => own_pid.map(|pid| ProcNotification {
                        kind: ProcEventKind::Exec,
                        pid,
                        ppid: 0,
                    }),
                    // `PROC_EVENT_EXIT` is the top bit, not 0x4 (that one is a uid change).
                    0x8000_0000 => own_pid.map(|pid| ProcNotification {
                        kind: ProcEventKind::Exit,
                        pid,
                        ppid: 0,
                    }),
                    _ => None,
                };
                notifications.extend(entry);
            }
        }

        // Messages are padded to 4-byte alignment.
        offset += (length + 3) & !3;
    }

    notifications
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_zeroed_buffer_yields_nothing() {
        assert!(parse_messages(&[0u8; 64]).is_empty());
    }

    #[test]
    fn open_reports_an_error_instead_of_panicking() {
        // Unprivileged callers get EPERM; a privileged one may succeed. Either way the
        // constructor must not panic and a failure must name the kernel's error.
        match ProcConnector::open() {
            Ok(mut connector) => {
                let _ = connector.drain();
            }
            Err(error) => {
                let kind = error.kind();
                assert!(
                    matches!(kind, io::ErrorKind::PermissionDenied | io::ErrorKind::Other),
                    "unexpected connector error: {error} ({kind:?})"
                );
            }
        }
    }
}
