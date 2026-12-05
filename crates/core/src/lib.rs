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
pub use store::{Incident, RetentionClass, Store, StoreError, Triage};
