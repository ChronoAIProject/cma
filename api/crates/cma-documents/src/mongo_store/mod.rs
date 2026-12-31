//! Durable document metadata. Source objects are supplied by the independently
//! configured object repository; no document content is stored in this collection.
pub mod deletion;
mod grants;
mod hooks;
pub use hooks::{commit_state, CommitOutcome, MongoDocumentHooks};
mod mongo;
mod write_plan;
mod object_authority;
mod object_reservations;
mod quota;
mod quota_baseline;
pub mod quota_cli;
pub use quota::IO;
pub use quota_baseline::{valid_activation, Inventory, MAX_MANIFEST_BYTES};
mod reclamation_binding;
mod reclamation_slots;
mod reclamation_store;
mod reclamation_worker;
mod source_commit;
pub use mongo::decode as decode_record;
pub use mongo::MongoDocumentStore;
pub use mongo::COLLECTION;
pub use quota::{MongoDocumentQuotaStore, QUOTA_COLLECTION};
pub use reclamation_worker::ReclamationWorker;

#[cfg(test)]
#[path = "hooks_tests.rs"]
mod test_hooks;
