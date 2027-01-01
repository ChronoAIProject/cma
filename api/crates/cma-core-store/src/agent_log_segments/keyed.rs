//! The durable attempt, admission and settlement of one keyed append.
use super::{publication::Publication, TransactionLogError};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};

#[doc(hidden)]
pub mod append;
pub mod claim;
mod preparation;
#[doc(hidden)]
pub mod rules;
#[doc(hidden)]
pub mod settlement;
pub use append::append;
pub use preparation::prepare;
pub use settlement::after_unknown;

pub struct Attempt {
    pub next: Agent,
    pub publication: Publication,
}

// formal: no decision — Report a driver error without its details.
fn driver(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("keyed Agent log publication storage is unavailable".into())
}

#[doc(hidden)]
// formal: blocked — Keep a domain refusal and hide the details of a driver error. | MongoDB driver error | The driver's text is not disclosed. | agent_log_keyed_append::a_keyed_append_keeps_every_domain_refusal
pub fn domain(error: TransactionLogError) -> SandboxStoreError {
    match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => driver(error),
    }
}
