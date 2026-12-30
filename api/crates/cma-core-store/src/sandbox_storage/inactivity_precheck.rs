//! Fail-closed read-only pre-check for inactivity pause admission.
//!
//! `sandbox_maintenance_candidates` includes both `Active` and `Paused`
//! Sandboxes so profile and runtime-update phases can inspect paused ones,
//! and `Phase::IdlePause` visits every returned candidate. When a valid
//! Sandbox is already guaranteed `NotEligible` (e.g., `Paused` or explicit
//! `always_on` under keep-alive-honouring causes), short-circuiting here
//! avoids an aborted multi-document write transaction and child/log reads.

use cma_kit_mongo::unsigned;
use layer2_core::sandbox::store::{SandboxInactivityPauseRequest, SandboxStoreError};
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::ReadConcern;

use crate::CoreStore;

type Decoder = fn(&Document) -> Result<Sandbox, SandboxStoreError>;

impl CoreStore {
    pub async fn inactivity_pause_fast_ineligible(
        &self,
        request: &SandboxInactivityPauseRequest,
        decode: Decoder,
    ) -> bool {
        if request.expected_policy_revision.is_some() {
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

pub fn document_is_fast_ineligible(
    document: &Document,
    request: &SandboxInactivityPauseRequest,
    decode: Decoder,
) -> bool {
    if request.expected_policy_revision.is_some() {
        return false;
    }
    let Ok(sandbox) = decode(document) else {
        return false;
    };
    if sandbox.id != request.sandbox_id {
        return false;
    }
    if sandbox.status == SandboxStatus::Active
        && request.cause.honours_keep_alive()
        && sandbox.profile.always_on == Some(true)
    {
        return true;
    }
    has_valid_maintenance_fields(document) && status_is_fast_ineligible(&sandbox)
}

fn status_is_fast_ineligible(current: &Sandbox) -> bool {
    !matches!(
        current.status,
        SandboxStatus::Active | SandboxStatus::Pausing
    )
}

fn has_valid_maintenance_fields(document: &Document) -> bool {
    let valid_last_seq = document
        .get_i64("last_seq")
        .ok()
        .is_some_and(|seq| unsigned(seq, "sandbox event sequence").is_ok());
    let valid_desktop_fence = match document.get("desktop_activity_fence") {
        None => true,
        Some(Bson::Int64(value)) => unsigned(*value, "desktop activity fence").is_ok(),
        Some(Bson::Int32(value)) => unsigned(i64::from(*value), "desktop activity fence").is_ok(),
        Some(_) => false,
    };
    valid_last_seq && valid_desktop_fence
}
