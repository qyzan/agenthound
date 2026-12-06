//! IPC over a unix socket — ARCHITECTURE §4/§11.1/§15, `docs/desktop.md` §5.

#[cfg(test)]
mod tests;

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::event::Event;

#[derive(Debug)]
pub enum IpcError {
    Io(std::io::Error),
    PeerUid,
    Token,
    Protocol,
    NotOwner,
    /// Another process answered on the socket: one daemon per socket (T-165).
    AlreadyRunning,
}

impl std::fmt::Display for IpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io: {e}"),
            Self::PeerUid => write!(f, "could not read peer credentials"),
            Self::Token => write!(f, "invalid session token"),
            Self::Protocol => write!(f, "protocol error"),
            Self::NotOwner => write!(f, "peer uid does not match daemon owner"),
            Self::AlreadyRunning => write!(
                f,
                "another daemon is already running on this socket; stop it before starting another"
            ),
        }
    }
}

impl std::error::Error for IpcError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for IpcError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Read the peer uid of a unix socket connection via `SO_PEERCRED`.
pub fn peer_uid(stream: &UnixStream) -> Result<u32, IpcError> {
    use std::os::unix::io::AsRawFd;

    let fd = stream.as_raw_fd();
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut _ as *mut _,
            &mut len,
        )
    };
    if rc != 0 {
        return Err(IpcError::PeerUid);
    }
    Ok(cred.uid)
}

pub fn owner_uid() -> u32 {
    unsafe { libc::getuid() }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Status {
    pub verdict: String,
    pub posture: String,
    pub sensors: Vec<String>,
    pub gaps: Vec<String>,
    /// `alerts.no_egress` / `--no-egress`: every remote sink and the heartbeat are off, only the
    /// audit log remains (T-194). `false` when the field is absent from an older answer.
    #[serde(default)]
    pub no_egress: bool,
    /// When §2's destination table started observing (RFC 3339). Before seven days of it,
    /// `dst_first_seen` is never true, and the window says so instead of reading as "nothing
    /// new" (T-202). Absent until the table exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seen_since: Option<String>,
    /// §5: `Learning (day n of 7)` while the first week runs; absent once the baseline is ready
    /// (T-221). The daemon decides it, so the window never depends on the window being open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learn: Option<String>,
    /// §6: the snoozes still running, so a muted rule or project is visible while it lasts
    /// (T-222). Absent when nothing is muted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snoozes: Vec<Snooze>,
    /// `detect.preset` (T-230): `quiet`, `balanced` or `strict` — the depth profile this run
    /// selected. Empty on an answer from a daemon that predates the field.
    #[serde(default)]
    pub profile: String,
    /// The sources that profile actually uses (T-230), e.g. `process: procfs poll` — what the run
    /// holds, never what it asked for. Absent when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    /// The rule bundle this run is using (T-232, ADR-0011): `shipped <date>`, `stable <version>
    /// (<date>)`, or the refusal that kept the last good one. Empty on an older daemon's answer.
    #[serde(default)]
    pub rules_bundle: String,
}

/// One §6 snooze in force (T-222): what is muted, why, and the unix second it lapses.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snooze {
    /// `rule` or `project`.
    pub scope: String,
    /// The rule id, or the project root.
    pub value: String,
    /// Why it was muted: §6 shows a mute with its reason.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    pub until: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionToken(String);

impl SessionToken {
    pub fn new() -> Self {
        Self::generate()
    }
    pub fn generate() -> Self {
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id();
        let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let input = format!("{now}:{pid}:{counter}");
        let hash = sha256_hex(input.as_bytes());
        Self(hash)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn verify(&self, other: &str) -> bool {
        self.0 == other
    }
    pub fn matches(&self, other: &SessionToken) -> bool {
        self.0 == other.0
    }
}

impl Default for SessionToken {
    fn default() -> Self {
        Self::new()
    }
}

use std::sync::atomic::AtomicU64;
static COUNTER: AtomicU64 = AtomicU64::new(0);

fn sha256_hex(input: &[u8]) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(input);
    let bytes = h.finalize();
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Where the session token for `socket` lives: `<socket>.token`, same directory, same 0600.
pub fn token_path(socket: impl AsRef<Path>) -> PathBuf {
    let mut os = socket.as_ref().as_os_str().to_os_string();
    os.push(".token");
    PathBuf::from(os)
}

fn write_token_file(socket: &Path, token: &str) -> Result<(), IpcError> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = token_path(socket);
    let mut file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)?;
    file.write_all(token.as_bytes()).map_err(IpcError::Io)?;
    file.write_all(b"\n").map_err(IpcError::Io)?;
    Ok(())
}

/// Read the token a daemon published next to its socket. `None` when the file is absent or
/// unreadable — a client then has no token, and the daemon refuses it rather than guessing.
pub fn read_token(socket: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(token_path(socket))
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// How many published events may wait for a subscriber. Two peak coalescing windows at
/// the 20 k events/s budget (ARCHITECTURE §6.9) — a subscriber that falls further behind
/// loses the oldest events and the count is reported, never hidden (§15, §6.8).
const SUBSCRIBER_BACKLOG: usize = 8192;

pub struct IpcServer {
    path: PathBuf,
    listener: UnixListener,
    token: SessionToken,
    owner: u32,
    status: Mutex<Status>,
    coalescer: Mutex<Coalescer<Event>>,
    dropped: AtomicU64,
}

impl IpcServer {
    pub fn bind(path: impl AsRef<Path>) -> Result<Self, IpcError> {
        Self::bind_with_token(path, SessionToken::new())
    }
    pub fn new(path: impl AsRef<Path>) -> Result<Self, IpcError> {
        Self::bind(path)
    }
    pub fn create(path: impl AsRef<Path>) -> Result<Self, IpcError> {
        Self::bind(path)
    }
    pub fn listen(path: impl AsRef<Path>) -> Result<Self, IpcError> {
        Self::bind(path)
    }
    /// Bind the socket and publish the session token next to it.
    ///
    /// The socket's `0600` and `SO_PEERCRED` only prove the peer is one of our processes; the
    /// token is the authentication, and a client that never holds it cannot call any method
    /// (`handle_request`). The app and the CLI therefore read it from `<socket>.token`, written
    /// `0600` by the daemon that owns the socket (`docs/desktop.md` §5, ARCHITECTURE §15).
    pub fn bind_with_token(path: impl AsRef<Path>, token: SessionToken) -> Result<Self, IpcError> {
        let path = path.as_ref().to_path_buf();
        if path.exists() {
            // A path that answers belongs to a live daemon: refuse it instead of unlinking it, so
            // two runs never take turns on one socket and append to one store (T-165). A refused
            // connect is a path a dead run left behind, and removing it is the recovery.
            match UnixStream::connect(&path) {
                Ok(_) => return Err(IpcError::AlreadyRunning),
                Err(_) => {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let listener = UnixListener::bind(&path)?;
        // 0600
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        let _ = fs::set_permissions(&path, perms);
        write_token_file(&path, token.as_str())?;
        let owner = owner_uid();
        Ok(Self {
            path,
            listener,
            token,
            owner,
            status: Mutex::new(Status::default()),
            coalescer: Mutex::new(Coalescer::new(Duration::from_millis(250))),
            dropped: AtomicU64::new(0),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn token(&self) -> &SessionToken {
        &self.token
    }
    pub fn owner_uid(&self) -> u32 {
        self.owner
    }

    pub fn accept(&self) -> Result<IpcConnection, IpcError> {
        let (stream, _) = self.listener.accept()?;
        let uid = peer_uid(&stream)?;
        if uid != self.owner {
            return Err(IpcError::NotOwner);
        }
        Ok(IpcConnection { stream, uid })
    }

    /// Make `accept` return instead of blocking, so a caller can poll the listener from its
    /// own tick loop (T-130).
    pub fn set_nonblocking(&self) -> Result<(), IpcError> {
        self.listener.set_nonblocking(true)?;
        Ok(())
    }

    /// A connection if one is waiting, `Ok(None)` when the listener would block.
    pub fn try_accept(&self) -> Result<Option<IpcConnection>, IpcError> {
        match self.listener.accept() {
            Ok((stream, _)) => {
                let uid = peer_uid(&stream)?;
                if uid != self.owner {
                    return Err(IpcError::NotOwner);
                }
                Ok(Some(IpcConnection { stream, uid }))
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(IpcError::Io(error)),
        }
    }

    /// The listener's fd, so the run loop can block in `poll(2)` until a client connects and
    /// still answer without a timer (T-183b).
    pub fn listener_fd(&self) -> std::os::fd::RawFd {
        use std::os::fd::AsRawFd;
        self.listener.as_raw_fd()
    }

    /// Remove the socket and its token file after the loop stops, so the next start is not
    /// refused by a stale socket (T-130).
    pub fn remove_socket(&self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(token_path(&self.path));
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
    pub fn set_status(&self, status: Status) {
        *self.status.lock().unwrap() = status;
    }

    pub fn status_get(&self) -> Status {
        self.status()
    }

    // events.subscribe helpers
    pub fn publish(&self, event: Event) {
        let dropped = self
            .coalescer
            .lock()
            .unwrap()
            .push_capped(event, SUBSCRIBER_BACKLOG);
        if dropped {
            self.dropped
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    /// Events dropped because the backlog was full (`events_dropped` in the UI).
    pub fn dropped_events(&self) -> u64 {
        self.dropped.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn pending_events(&self) -> Vec<Event> {
        self.coalescer.lock().unwrap().pending()
    }
    pub fn drain_events(&self) -> Vec<Event> {
        self.coalescer.lock().unwrap().flush()
    }
    pub fn subscribe_coalesced(&self) -> Vec<Event> {
        self.coalescer.lock().unwrap().flush()
    }
    pub fn coalesced_events(&self) -> Vec<Event> {
        self.coalescer.lock().unwrap().flush_if_ready()
    }
    /// One coalesced batch for `events.subscribe`: empty until the 250 ms window closes.
    pub fn take_events(&self) -> (Vec<Event>, u64) {
        let batch = self.coalesced_events();
        (batch, self.dropped_events())
    }
}

pub struct IpcConnection {
    pub stream: UnixStream,
    pub uid: u32,
}

impl IpcConnection {
    pub fn peer_uid(&self) -> u32 {
        self.uid
    }
    pub fn read_line(&mut self) -> Result<String, IpcError> {
        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            match self.stream.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {
                    buf.push(byte[0]);
                    if byte[0] == b'\n' {
                        break;
                    }
                }
                Err(e) => return Err(IpcError::Io(e)),
            }
        }
        String::from_utf8(buf).map_err(|_| IpcError::Protocol)
    }
    pub fn write_line(&mut self, line: &str) -> Result<(), IpcError> {
        self.stream
            .write_all(line.as_bytes())
            .map_err(IpcError::Io)?;
        self.stream.write_all(b"\n").map_err(IpcError::Io)?;
        Ok(())
    }
}

#[derive(Debug)]
pub struct Coalescer<T> {
    window: Duration,
    first: Option<Instant>,
    pending: std::collections::VecDeque<T>,
}

impl<T> Coalescer<T> {
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            first: None,
            pending: std::collections::VecDeque::new(),
        }
    }
    pub fn with_window(window: Duration) -> Self {
        Self::new(window)
    }
    pub fn default_250ms() -> Self {
        Self::new(Duration::from_millis(250))
    }
    pub fn window(&self) -> Duration {
        self.window
    }
    pub fn push(&mut self, item: T) {
        self.first.get_or_insert_with(Instant::now);
        self.pending.push_back(item);
    }
    /// Push, dropping the oldest item once `cap` are waiting. Returns whether an item
    /// was dropped, so the caller can count it.
    pub fn push_capped(&mut self, item: T, cap: usize) -> bool {
        let dropped = self.pending.len() >= cap && self.pending.pop_front().is_some();
        self.push(item);
        dropped
    }
    pub fn pending(&self) -> Vec<T>
    where
        T: Clone,
    {
        self.pending.iter().cloned().collect()
    }
    pub fn len(&self) -> usize {
        self.pending.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
    pub fn flush(&mut self) -> Vec<T> {
        self.first = None;
        self.pending.drain(..).collect()
    }
    pub fn take(&mut self) -> Vec<T> {
        self.flush()
    }
    pub fn drain(&mut self) -> Vec<T> {
        self.flush()
    }
    pub fn pop_all(&mut self) -> Vec<T> {
        self.flush()
    }
    pub fn flush_if_ready(&mut self) -> Vec<T> {
        if self.pending.is_empty() {
            return Vec::new();
        }
        if let Some(first) = self.first
            && first.elapsed() >= self.window
        {
            return self.flush();
        }
        Vec::new()
    }
    pub fn drain_ready(&mut self) -> Option<Vec<T>> {
        let v = self.flush_if_ready();
        if v.is_empty() { None } else { Some(v) }
    }
    pub fn coalesced(&mut self) -> Vec<T> {
        self.flush_if_ready()
    }
}

// Request/response helpers
#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub method: String,
    pub token: Option<String>,
    /// Method arguments (`docs/desktop.md` §5). Absent for the methods that need none, which is
    /// what the window sends today through `daemon_request`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<serde_json::Value>,
}

impl Request {
    /// A request without arguments, the shape every existing caller builds.
    pub fn new(method: impl Into<String>, token: Option<String>) -> Self {
        Self {
            method: method.into(),
            token,
            args: None,
        }
    }

    /// The arguments as an object, or an empty object when the request carried none.
    pub fn arguments(&self) -> serde_json::Value {
        self.args.clone().unwrap_or_else(|| serde_json::json!({}))
    }
}

/// The methods a process serves on top of the two that need the [`IpcServer`]'s own state.
///
/// `core` owns the token check and the socket; the daemon owns the store, the settings reader
/// and the inventory, so it implements this and `handle_request_with` delegates to it. A method
/// that is not implemented here is still refused as `unknown method` — the surface never grows
/// a silent success.
pub trait Methods {
    fn call(&self, method: &str, args: &serde_json::Value) -> Result<serde_json::Value, String>;
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    pub result: Option<serde_json::Value>,
    pub error: Option<String>,
}

pub fn handle_request(server: &IpcServer, req: &Request) -> Response {
    handle_request_with(server, req, None)
}

/// Serve one request, delegating every method beyond `status.get`/`events.subscribe` to
/// `methods` (the daemon's implementation of `docs/desktop.md` §5).
pub fn handle_request_with(
    server: &IpcServer,
    req: &Request,
    methods: Option<&dyn Methods>,
) -> Response {
    // The socket's `0600` and the `SO_PEERCRED` uid check only establish that a peer is
    // one of our processes; the per-session bearer token is the authentication
    // (ARCHITECTURE §15). Every method needs it — no tokenless handshake exists in
    // `docs/desktop.md` §5, so a missing token is refused, not treated as absent.
    let Some(token) = req.token.as_deref() else {
        return Response {
            ok: false,
            result: None,
            error: Some("missing token".to_string()),
        };
    };
    if !server.token().verify(token) {
        return Response {
            ok: false,
            result: None,
            error: Some("invalid token".to_string()),
        };
    }
    match req.method.as_str() {
        "status.get" => {
            let status = server.status_get();
            Response {
                ok: true,
                result: serde_json::to_value(status).ok(),
                error: None,
            }
        }
        // `docs/desktop.md` §5: one subscription per window, coalesced server-side at
        // 250 ms. The batch is empty until that window closes; `dropped` is cumulative so
        // a slow subscriber is visible as a degradation, not as silence.
        "events.subscribe" => {
            let (events, dropped) = server.take_events();
            Response {
                ok: true,
                result: Some(serde_json::json!({
                    "subscribed": true,
                    "events": events,
                    "dropped": dropped,
                })),
                error: None,
            }
        }
        method => match methods {
            Some(methods) => match methods.call(method, &req.arguments()) {
                Ok(result) => Response {
                    ok: true,
                    result: Some(result),
                    error: None,
                },
                Err(error) => Response {
                    ok: false,
                    result: None,
                    error: Some(error),
                },
            },
            None => Response {
                ok: false,
                result: None,
                error: Some("unknown method".to_string()),
            },
        },
    }
}

// Client helper
pub fn connect(path: impl AsRef<Path>) -> Result<UnixStream, IpcError> {
    Ok(UnixStream::connect(path)?)
}

pub fn request(path: impl AsRef<Path>, req: &Request) -> Result<Response, IpcError> {
    let mut stream = connect(path)?;
    let line = serde_json::to_string(req).map_err(|_| IpcError::Protocol)?;
    stream.write_all(line.as_bytes()).map_err(IpcError::Io)?;
    stream.write_all(b"\n").map_err(IpcError::Io)?;
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                buf.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
            }
            Err(e) => return Err(IpcError::Io(e)),
        }
    }
    let resp: Response =
        serde_json::from_str(std::str::from_utf8(&buf).map_err(|_| IpcError::Protocol)?)
            .map_err(|_| IpcError::Protocol)?;
    Ok(resp)
}
