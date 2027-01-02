//! Records and accounting for the measured custody index.

pub mod model;
pub mod root_store;
pub mod preview;
pub mod reader;
pub mod sharded_reader;
mod sharded_writer;
pub mod writer;
pub mod backfill;
pub mod ledger;
mod sharded_backfill;
mod sharded_certify;
pub mod sharded_capacity;
pub mod sharded_generation;

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("measured observation custody is unavailable or unresolved")]
    Unavailable,
    #[error("retained measured observation fails integrity validation")]
    Corrupt,
}
