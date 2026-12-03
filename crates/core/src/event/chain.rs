//! `id`/`prev` hash chain (§1).

use std::fmt;

use super::{Event, EventId, canonical, digest};

/// Seals events in arrival order and remembers the chain head.
///
/// One `Chain` per writer. `seal` is the only way to obtain an `id`, so an unsealed event
/// can never be stored as if it were chained.
#[derive(Debug, Default)]
pub struct Chain {
    prev: Option<EventId>,
    last_mono: Option<u64>,
}

impl Chain {
    /// A chain that starts at genesis (`prev` absent).
    pub fn new() -> Self {
        Self::default()
    }

    /// Resume after the last stored event, for a writer that just restarted.
    pub fn after(last: &Event) -> Result<Self, ChainError> {
        let id = last.id.clone().ok_or(ChainError::Unsealed)?;
        Ok(Self {
            prev: Some(id),
            last_mono: Some(last.mono),
        })
    }

    pub fn head(&self) -> Option<&EventId> {
        self.prev.as_ref()
    }

    pub fn last_mono(&self) -> Option<u64> {
        self.last_mono
    }

    /// Link `event` into the chain and return it with `id` and `prev` set.
    ///
    /// `mono` may repeat but must not go backwards: ties are ordered by insertion, and a
    /// regression means the clock or the feed is wrong.
    pub fn seal(&mut self, event: Event) -> Result<Event, ChainError> {
        if event.id.is_some() {
            return Err(ChainError::AlreadySealed);
        }

        if let Some(previous) = self.last_mono {
            if event.mono < previous {
                return Err(ChainError::MonoRegressed {
                    previous,
                    next: event.mono,
                });
            }
        }

        // `prev` must be part of the hashed payload, so set it before hashing, not after:
        // a later row that stores a `prev` its own hash never covered fails replay.
        let mut sealed = Event {
            id: None,
            prev: self.prev.clone(),
            ..event
        };
        let payload = canonical(&sealed, false)?;
        let id = digest(sealed.prev.as_ref(), &payload);
        sealed.id = Some(id.clone());

        self.prev = Some(id);
        self.last_mono = Some(sealed.mono);
        Ok(sealed)
    }
}

#[derive(Debug)]
pub enum ChainError {
    /// `Chain::after` was handed an event that was never sealed.
    Unsealed,
    /// The event already carries an `id`; sealing it again would rewrite history.
    AlreadySealed,
    /// The event is sealed but has no `prev`. Only a chain we seal ourselves may start
    /// at genesis; accepting a foreign one would let a caller reset the head.
    SealedWithoutPrev,
    /// `mono` went backwards, so ordering would no longer be trustworthy.
    MonoRegressed {
        previous: u64,
        next: u64,
    },
    Encode(serde_json::Error),
}

impl fmt::Display for ChainError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsealed => formatter.write_str("event has no id; it was never sealed"),
            Self::AlreadySealed => formatter.write_str("event is already sealed"),
            Self::SealedWithoutPrev => formatter.write_str(
                "event is sealed but has no prev; refusing to adopt it as the chain head",
            ),
            Self::MonoRegressed { previous, next } => write!(
                formatter,
                "mono went backwards: previous {previous}, next {next}"
            ),
            Self::Encode(error) => write!(formatter, "could not encode event: {error}"),
        }
    }
}

impl std::error::Error for ChainError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Encode(error) => Some(error),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for ChainError {
    fn from(error: serde_json::Error) -> Self {
        Self::Encode(error)
    }
}
