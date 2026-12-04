//! JSONL encode and verified replay (§1).

use std::collections::HashSet;
use std::fmt;

use serde::Deserialize;
use serde_json::Value;

use super::{Event, EventId, canonical, canonical_value, digest};

/// Encode one event as a stored line: canonical JSON plus `\n`.
pub fn to_line(event: &Event) -> Result<String, serde_json::Error> {
    let mut line = canonical(event, true)?;
    line.push('\n');
    Ok(line)
}

/// Decode one stored line (with or without its trailing newline).
pub fn from_line(line: &str) -> Result<Event, serde_json::Error> {
    serde_json::from_str(line.trim_end())
}

/// What replay found. Events are returned even when the chain is broken, so a caller can
/// show what was read instead of a blank window.
#[derive(Debug, Default)]
pub struct Replay {
    pub events: Vec<Event>,
    pub issues: Vec<ChainIssue>,
    /// Gaps the store explained as a cap eviction: a survivor's `prev` names a row
    /// that retention removed, so the step is a trim, not a break.
    pub trims: usize,
}

impl Replay {
    pub fn is_intact(&self) -> bool {
        self.issues.is_empty()
    }
}

/// A break in the chain. Each variant carries what `log.tamper` needs (§1.1) so storage
/// can turn it into an event without re-deriving anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChainIssue {
    /// A row without `id`: it cannot be part of the chain.
    MissingId { row: u64 },
    /// `prev` does not name the previous row's `id`.
    PrevMismatch {
        row: u64,
        expected: Option<EventId>,
        found: Option<EventId>,
    },
    /// The row's content does not hash to its `id`.
    IdMismatch {
        row: u64,
        expected: EventId,
        found: EventId,
    },
    /// `mono` is lower than the previous row's.
    MonoRegressed { row: u64, previous: u64, found: u64 },
}

impl ChainIssue {
    /// 1-based line number within the replayed input.
    pub fn row(&self) -> u64 {
        match self {
            Self::MissingId { row }
            | Self::PrevMismatch { row, .. }
            | Self::IdMismatch { row, .. }
            | Self::MonoRegressed { row, .. } => *row,
        }
    }
}

impl fmt::Display for ChainIssue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingId { row } => write!(formatter, "row {row}: no id"),
            Self::PrevMismatch {
                row,
                expected,
                found,
            } => write!(
                formatter,
                "row {row}: prev is {found:?}, expected {expected:?}"
            ),
            Self::IdMismatch {
                row,
                expected,
                found,
            } => write!(
                formatter,
                "row {row}: id does not match its content (id {found}, computed {expected})"
            ),
            Self::MonoRegressed {
                row,
                previous,
                found,
            } => write!(
                formatter,
                "row {row}: mono went backwards ({found} after {previous})"
            ),
        }
    }
}

/// Parse and verify a JSONL log.
///
/// Blank lines are skipped. The first row may carry a `prev` (a rotated or resumed file),
/// so the expected `prev` is adopted from it rather than required to be null.
pub fn replay<'a, I>(lines: I) -> Result<Replay, serde_json::Error>
where
    I: IntoIterator<Item = &'a str>,
{
    replay_with_evicted(lines, &HashSet::new())
}

/// Parse and verify a JSONL log, treating a gap whose `prev` names an evicted row as
/// a trim instead of tampering (T-124). Everything else is reported exactly as
/// [`replay`] does: a genuine `PrevMismatch` still appears in `issues`.
pub fn replay_with_evicted<'a, I>(
    lines: I,
    evicted: &HashSet<EventId>,
) -> Result<Replay, serde_json::Error>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut replay = Replay::default();
    let mut expected_prev: Option<Option<EventId>> = None;
    let mut previous_mono: Option<u64> = None;

    for (index, line) in lines.into_iter().enumerate() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }

        let row = index as u64 + 1;
        let value: Value = serde_json::from_str(line)?;
        let event = Event::deserialize(&value)?;

        if let Some(expected) = &expected_prev
            && expected != &event.prev
        {
            // A cap eviction removes rows a survivor still names as its predecessor.
            // Only a gap that is not accounted for is a break.
            if event
                .prev
                .as_ref()
                .is_some_and(|found| evicted.contains(found))
            {
                replay.trims += 1;
            } else {
                replay.issues.push(ChainIssue::PrevMismatch {
                    row,
                    expected: expected.clone(),
                    found: event.prev.clone(),
                });
            }
        }

        match &event.id {
            Some(found) => {
                let payload = canonical_value(value, false)?;
                let computed = digest(event.prev.as_ref(), &payload);
                if &computed != found {
                    replay.issues.push(ChainIssue::IdMismatch {
                        row,
                        expected: computed,
                        found: found.clone(),
                    });
                }
            }
            None => replay.issues.push(ChainIssue::MissingId { row }),
        }

        if let Some(previous) = previous_mono
            && event.mono < previous
        {
            replay.issues.push(ChainIssue::MonoRegressed {
                row,
                previous,
                found: event.mono,
            });
        }

        expected_prev = Some(event.id.clone());
        previous_mono = Some(event.mono);
        replay.events.push(event);
    }

    Ok(replay)
}
