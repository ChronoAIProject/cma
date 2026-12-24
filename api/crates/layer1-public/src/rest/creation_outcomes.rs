//! Wire identity and minimal evidence for a single Sandbox creation.

use layer2_core::{operation::valid_idempotency_key, SubjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

pub(super) mod routes;
pub use routes::{problem, router, AuthorizedLookup, Backend, Begin, Submission};

mod to_cma_core_store;
pub use to_cma_core_store::hash_fields;
pub use to_cma_core_store::is_covered_key;
pub use to_cma_core_store::lower_hex;
pub use to_cma_core_store::Algorithm;
pub use to_cma_core_store::Identity;
pub use to_cma_core_store::IdentityError;
pub use to_cma_core_store::KeyPeriod;
pub use to_cma_core_store::LookupRequest;
pub use to_cma_core_store::Operation;
pub use to_cma_core_store::Outcome;
pub use to_cma_core_store::RefusalCode;
pub use to_cma_core_store::RequestFingerprint;
pub use to_cma_core_store::UnknownReason;
pub use to_cma_core_store::ValidationRefusal;

pub const LOOKUP_PATH: &str = "/api/v1/sandbox-creation-outcomes/lookup";

pub const MAX_LOOKUP_BYTES: usize = 2048;

pub fn wire_digest(bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"nyxid:cma-sandbox-creation:wire-v1\0");
    hash.update(bytes);
    format!("{:x}", hash.finalize())
}

#[derive(Serialize, ToSchema)]
pub struct LookupResponse {
    pub version: u8,
    pub deployment: String,
    pub operation: Operation,
    pub identity_digest: String,
    pub result: Outcome,
}

#[cfg(test)]
mod tests;
