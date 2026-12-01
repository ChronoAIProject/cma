//! CMA's opaque channel-record transport.

mod client;
pub mod import;
mod kind;
pub mod mongo;
mod retention;

pub(crate) use client::{AdmissionRootWrite, AuthorityGuard, DiscoveryHead, ReadFailure};
pub use client::{RecordClient, RecordError, RecordHead, RecordValue};
pub use kind::RecordKind;
pub(crate) use mongo::{CancelCreate, CreateConnectionClaim};
