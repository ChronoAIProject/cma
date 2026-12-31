//! Fail-closed read-only pre-check for inactivity pause admission.
//!
//! `sandbox_maintenance_candidates` includes both `Active` and `Paused`
//! Sandboxes so profile and runtime-update phases can inspect paused ones,
//! and `Phase::IdlePause` visits every returned candidate. When a valid
//! Sandbox is already guaranteed `NotEligible` (e.g., `Paused` or explicit
//! `always_on` under keep-alive-honouring causes), short-circuiting here
//! avoids an aborted multi-document write transaction and child/log reads.

use layer2_core::sandbox::store::{SandboxInactivityPauseRequest, SandboxStoreError};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::ReadConcern;

use crate::CoreStore;

pub mod rules;
use rules::{
    decode_pause_row, fast_ineligible_for_cause, pause_lookup, pause_read_row, pause_status,
    DesktopFence, PauseSnapshot,
};

type Decoder = fn(&Document) -> Result<Sandbox, SandboxStoreError>;

impl CoreStore {
    // formal: core — Apply the checked ID filter to the existing majority read and forward its selected row. | MongoDB majority read | Absent rows and driver errors fall through to the caller's transaction. | sandbox_storage::inactivity_precheck::rules::pause_lookup
    pub async fn inactivity_pause_fast_ineligible(
        &self,
        request: &SandboxInactivityPauseRequest,
        decode: Decoder,
    ) -> bool {
        let Some((field, value)) = pause_lookup(
            request.expected_policy_revision,
            request.sandbox_id.as_str(),
        ) else {
            return false;
        };
        let row = self
            .sandboxes()
            .find_one(doc! { field: value })
            .read_concern(ReadConcern::majority())
            .await;
        pause_read_row(row)
            .is_some_and(|document| document_is_fast_ineligible(&document, request, decode))
    }
}

// formal: core — Route the supplied Sandbox decoder and pass its original identity, status, keep-alive and BSON field observations to the refusal rule. | BSON Document and Layer 2 Sandbox | Read last_seq as Int64 and preserve absent or signed Desktop fence observations. | sandbox_storage::inactivity_precheck::rules::fast_ineligible_for_cause
pub fn document_is_fast_ineligible(
    document: &Document,
    request: &SandboxInactivityPauseRequest,
    decode: Decoder,
) -> bool {
    let Some(sandbox) = decode_pause_row(request.expected_policy_revision, document, decode) else {
        return false;
    };
    let desktop_fence = match document.get("desktop_activity_fence") {
        None => DesktopFence::Absent,
        Some(Bson::Int64(value)) => DesktopFence::Integer(*value),
        Some(Bson::Int32(value)) => DesktopFence::Integer(i64::from(*value)),
        Some(_) => DesktopFence::Other,
    };
    fast_ineligible_for_cause(
        request.sandbox_id.as_str(),
        request.cause,
        PauseSnapshot {
            sandbox_id: sandbox.id.as_str(),
            status: pause_status(sandbox.status),
            always_on: sandbox.profile.always_on,
            last_seq: document.get_i64("last_seq").ok(),
            desktop_fence,
        },
    )
}
