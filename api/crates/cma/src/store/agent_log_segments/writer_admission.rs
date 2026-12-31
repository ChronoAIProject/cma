//! Compatibility exports for the existing transaction owners.
#[cfg(test)]
pub(in crate::store) use cma_core_store::agent_log_segments::writer_admission::admit_publication as admit;
pub(in crate::store) use cma_core_store::agent_log_segments::writer_admission::{
    admit_pending_worker, read, Admission, AdmissionKind, COLLECTION, PENDING_WORKER_PREFIX,
};
