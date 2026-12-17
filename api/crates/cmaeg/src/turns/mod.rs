//! Bounded, stateless provider turn execution and drain.
mod audience;
pub mod execution_receipt;
pub(crate) mod metadata;
pub mod observer;
pub mod outcomes;
mod preparation;
mod projection;
pub(crate) use projection::Projection;
pub mod render_input;
pub mod render_media;
pub mod routed;
pub use cmaeg_execution::turns::sequencer;
pub mod tracker;
pub use tracker::TurnTracker;
