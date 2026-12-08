//! CMA's opaque channel-record transport.

mod client;
pub mod import;
mod kind;
pub mod mongo;
mod retention;
pub mod schema_console;

#[cfg(test)]
pub(crate) use client::probe_whatsapp_flows_with_timeout;
pub(crate) use client::{AdmissionRootWrite, AuthorityGuard, DiscoveryHead, ReadFailure};
pub use client::{RecordClient, RecordError, RecordHead, RecordValue};
pub use cmaeg_storage::records::migration_ledger;
pub use kind::RecordKind;
pub(crate) use mongo::{CancelCreate, CreateConnectionClaim, WhatsappFlowsReadiness};
