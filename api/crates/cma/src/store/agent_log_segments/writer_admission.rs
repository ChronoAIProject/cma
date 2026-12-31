//! Compatibility exports for the existing transaction owners.
pub(in crate::store) use cma_core_store::agent_log_segments::writer_admission::COLLECTION;
#[cfg(test)]
pub(in crate::store) use cma_core_store::agent_log_segments::writer_admission::{
    admit_publication as admit, read, Admission, AdmissionKind,
};
