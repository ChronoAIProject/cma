//! Fail-closed read-only pre-check for inactivity pause admission.
//!
//! `sandbox_maintenance_candidates` includes both `Active` and `Paused`
//! Sandboxes so profile and runtime-update phases can inspect paused ones,
//! and `Phase::IdlePause` visits every returned candidate. When a valid
//! Sandbox is already guaranteed `NotEligible` (e.g., `Paused` or explicit
//! `always_on` under keep-alive-honouring causes), short-circuiting here
//! avoids an aborted multi-document write transaction and child/log reads.

use layer2_core::sandbox::store::{SandboxInactivityPauseRequest, SandboxStoreError};
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::ReadConcern;

use crate::CoreStore;

pub mod rules;
use rules::{fast_ineligible, unpinned_pause, DesktopFence, PauseSnapshot, PauseStatus};

type Decoder = fn(&Document) -> Result<Sandbox, SandboxStoreError>;

impl CoreStore {
    // formal: blocked — Use the checked revision gate before the MongoDB majority lookup and decode.
    pub async fn inactivity_pause_fast_ineligible(
        &self,
        request: &SandboxInactivityPauseRequest,
        decode: Decoder,
    ) -> bool {
        if !unpinned_pause(request.expected_policy_revision) {
            return false;
        }
        match self
            .sandboxes()
            .find_one(doc! { "_id": request.sandbox_id.as_str() })
            .read_concern(ReadConcern::majority())
            .await
        {
            Ok(Some(document)) => document_is_fast_ineligible(&document, request, decode),
            _ => false,
        }
    }
}

// formal: blocked — Decode the original Sandbox and raw BSON observations for fast_ineligible.
pub fn document_is_fast_ineligible(
    document: &Document,
    request: &SandboxInactivityPauseRequest,
    decode: Decoder,
) -> bool {
    if !unpinned_pause(request.expected_policy_revision) {
        return false;
    }
    let Ok(sandbox) = decode(document) else {
        return false;
    };
    let status = match sandbox.status {
        SandboxStatus::Active => PauseStatus::Active,
        SandboxStatus::Pausing => PauseStatus::Pausing,
        _ => PauseStatus::Other,
    };
    let desktop_fence = match document.get("desktop_activity_fence") {
        None => DesktopFence::Absent,
        Some(Bson::Int64(value)) => DesktopFence::Integer(*value),
        Some(Bson::Int32(value)) => DesktopFence::Integer(i64::from(*value)),
        Some(_) => DesktopFence::Other,
    };
    fast_ineligible(
        request.sandbox_id.as_str(),
        request.expected_policy_revision,
        request.cause.honours_keep_alive(),
        PauseSnapshot {
            sandbox_id: sandbox.id.as_str(),
            status,
            always_on: sandbox.profile.always_on,
            last_seq: document.get_i64("last_seq").ok(),
            desktop_fence,
        },
    )
}
