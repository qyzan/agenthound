//! Signature loading, install scanners, registry resolution, and cold-scan state machine.

pub mod persistence;
pub mod posture;
pub mod registry;
pub mod report;
pub mod scan;
pub mod signature;
pub mod state;

pub use persistence::*;
pub use posture::{AgentPosture, PostureInputs, PostureReport};
pub use registry::*;
pub use report::*;
pub use scan::*;
pub use signature::*;
pub use state::*;
