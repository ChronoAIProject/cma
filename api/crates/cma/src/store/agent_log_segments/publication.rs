//! Legacy facade for immutable Agent log publication receipts.

pub(in crate::store) use cma_core_store::agent_log_storage::{
    publication_admission::{publication_identity as identity, PublicationIdentity},
    publication_receipt::{agent_digest, request_digest, result_digest, Publication},
};
