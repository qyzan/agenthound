//! Event model, bus, SQLite store, settings, HMAC digests, and IPC contracts.
//!
//! `event` is the envelope from `docs/detection-spec.md` §1: typed fields, canonical
//! JSON, the `id`/`prev` hash chain, and JSONL encode + verified replay.

pub mod event;
pub mod ipc;
pub mod settings;
pub mod store;

pub use event::{
    Chain, ChainError, ChainIssue, Event, EventId, EventKind, ExtraError, Fidelity, Proc,
    ProcAgent, Replay, SecretRef, Sensor,
};
pub use ipc::{IpcError, IpcServer, SessionToken, Status};
pub use store::{
    AllowEntry, Incident, PruneReport, RetentionClass, SnoozeEntry, Store, StoreError, Triage,
};

/// The canonical origin of an absolute URL — `scheme://host:port`, lowercased, with the default
/// port filled in — or `None` without a scheme or a host.
///
/// §6.1's allowlist compares this string, so `https://API.example.com/v1/` and
/// `https://api.example.com` are one entry and one decision (T-220).
pub fn origin_of(value: &str) -> Option<String> {
    let (scheme, rest) = value.split_once("://")?;
    let scheme = scheme.trim().to_ascii_lowercase();
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let authority = rest.split('/').next().unwrap_or(rest);
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    if authority.is_empty() {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
            (host.to_ascii_lowercase(), port.parse::<u16>().ok()?)
        }
        _ => (
            authority.to_ascii_lowercase(),
            match scheme.as_str() {
                "https" => 443,
                "http" => 80,
                _ => return None,
            },
        ),
    };
    if host.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{host}:{port}"))
}
