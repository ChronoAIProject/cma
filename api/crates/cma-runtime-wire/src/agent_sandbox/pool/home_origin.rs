use crate::agent_process_identity::unsigned_decimal_text;
use crate::home_volume::{HomeVolumeAuthority, HomeVolumeRequest};
use sha2::{Digest, Sha256};

mod framing;

use super::claim::NativePoolClaim;
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Exact Claim, Sandbox and PVC identities observed before runtime admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct NativePoolHomeOrigin<Request> {
    pub claim: NativePoolClaim<Request>,
    pub sandbox_uid: String,
    pub pvc_uid: String,
}

impl<Request> NativePoolHomeOrigin<Request> {
    /// Assemble the authority fields already observed for this native Home.
    // formal: no decision — Store the supplied Claim, Sandbox UID and PVC UID in order.
    pub fn new(claim: NativePoolClaim<Request>, sandbox_identity: String, storage_identity: String) -> Self {
        Self { claim, sandbox_uid: sandbox_identity, pvc_uid: storage_identity }
    }
}

impl<Request: HomeVolumeAuthority> NativePoolHomeOrigin<Request> {
    // formal: no decision — Forward the complete origin and original provider scope and allocation request.
    pub fn validate_for(
        &self,
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
    ) -> Result<(), Request::Error> {
        Request::validate_origin(self, namespace, controller, request)
    }

    // formal: no decision — Forward the same retained native origin to the provider storage policy.
    pub fn storage_reference(&self) -> Result<String, Request::Error> {
        Request::storage_reference(self)
    }
}

#[cfg(verus_keep_ghost)]
include!("home_origin_exports_spec.rs");

/// Deterministic Warm Pool v2 `SandboxClaim` resource name (`cma-claim-<48-hex>`).
///
/// The 48-hex suffix is byte-for-byte identical to `WP-0`'s
/// `layer2_core::operation_keys::DeterministicKeyTree::pool_claim_name`
/// (length-framed SHA-256 with domain prefix `b"cma:v2:pool-claim:"`).
// formal: blocked — Hash the ordered deployment, Sandbox and generation frame and render the first 48 lowercase hexadecimal characters. | sha2 | Sha256 owns hash computation. The decimal representation, framing and name construction have checked contracts. | prompt_identity::retained_request_identity_digests_match_literal_fixtures
pub fn v2_claim_name(deployment: &str, sandbox_id: &str, generation: u64) -> String {
    let generation = unsigned_decimal_text(generation);
    let mut digest = Sha256::new();
    framing::encode_claim_name(&mut digest, deployment, sandbox_id, &generation);
    framing::claim_name_from_digest(&digest.finalize().into())
}
