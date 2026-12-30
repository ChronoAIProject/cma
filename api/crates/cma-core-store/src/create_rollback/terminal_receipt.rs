//! Decode and validate the stored Create rollback receipt without starting a transaction.

use super::{DetachedHomeAuthority, RollbackHome};
use layer2_core::sandbox::{
    lifecycle::MajorOpKind, Sandbox, SandboxHome, SandboxStatus, SandboxStoreError,
};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson::{self, doc, Bson, Document};

pub const DETACHED_AUTHORITY: &str = "warm_pool_v2_detached_authority";
pub const PREPARED_CLAIM_CLEANUP: &str = "op_prepared_claim_cleanup";

// formal: open — Require both Failed status projections and the rollback lease phase on the terminal predicate. | checks::create_rollback::terminal_predicate_keeps_status_and_phase
pub fn predicate(mut replay: Document) -> Document {
    // The receipt digest does not prove the current rollback status and phase.
    replay.insert(
        "$expr",
        doc! {"$and": [
            {"$eq": ["$status", SandboxStatus::Failed.as_str()]},
            {"$eq": ["$record.status", SandboxStatus::Failed.as_str()]},
            {"$eq": ["$op_lease.phase", "fencing_rollback"]},
        ]},
    );
    replay
}

// formal: open — Decode the status only when both stored copies agree. | checks::create_rollback::status_requires_equal_top_level_and_record
pub fn status(row: &Document) -> Result<SandboxStatus, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid Sandbox status".into());
    let Some(value @ Bson::String(top_level)) = row.get("status") else {
        return Err(invalid());
    };
    let record_status = row
        .get_document("record")
        .and_then(|record| record.get_str("status"))
        .map_err(|_| SandboxStoreError::Corrupt("invalid Sandbox record status".into()))?;
    if top_level.as_str() != record_status {
        return Err(SandboxStoreError::Corrupt(
            "Sandbox query status disagrees with its record".into(),
        ));
    }
    bson::deserialize_from_bson(value.clone()).map_err(|_| invalid())
}

// formal: open — Bind the observed Home and reject incompatible release or cleanup authority. | checks::create_rollback::rollback_home_requires_exact_custody
pub fn bind_rollback_home(
    failed: &mut Sandbox,
    kind: MajorOpKind,
    observed_home: Option<RollbackHome>,
    detached_home: Option<&DetachedHomeAuthority>,
    claim_cleanup: Option<&NativePoolCleanup>,
) -> Result<(), SandboxStoreError> {
    if let Some(detached) = detached_home {
        if kind != MajorOpKind::ProvisionSandbox || observed_home.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        let origin = detached
            .home_receipt
            .native_authority
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        match failed.lifecycle.home.as_deref_mut() {
            None => {
                failed.lifecycle.home = Some(Box::new(SandboxHome {
                    request: detached.home_attachment.request.clone(),
                    receipt: Some(detached.home_receipt.clone()),
                    released: false,
                    native_pool: None,
                }));
            }
            Some(home)
                if !home.released && home.native_pool.is_none() && home.receipt.is_none() =>
            {
                if home.request != detached.home_attachment.request {
                    return Err(SandboxStoreError::Conflict);
                }
                home.bind(detached.home_receipt.clone())
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            }
            Some(home)
                if !home.released
                    && home.native_pool.is_none()
                    && home.receipt.as_ref() == Some(&detached.home_receipt) => {}
            Some(_) => return Err(SandboxStoreError::Conflict),
        }
        let cleanup = claim_cleanup.ok_or(SandboxStoreError::Conflict)?;
        if cleanup.claim.as_ref() != Some(&origin.claim)
            || !cleanup
                .members
                .iter()
                .any(|m| m.name == detached.sandbox_name && m.uid == origin.sandbox_uid)
        {
            return Err(SandboxStoreError::Conflict);
        }
        return Ok(());
    }
    let unreconciled_home = failed
        .lifecycle
        .home
        .as_deref_mut()
        .filter(|home| !home.released && home.receipt.is_none() && home.native_pool.is_none());
    match (unreconciled_home, observed_home) {
        (Some(home), Some(RollbackHome::Observed(receipt))) => home
            .bind(*receipt)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
        (Some(_), Some(RollbackHome::Outstanding)) => {}
        (Some(home), None) => home.released = true,
        (None, Some(_)) => return Err(SandboxStoreError::Conflict),
        (None, None) => {}
    }
    if let Some(cleanup) = claim_cleanup {
        let native = failed
            .lifecycle
            .home
            .as_deref_mut()
            .and_then(|home| home.native_pool.as_deref_mut())
            .filter(|native| cleanup.request == native.request)
            .ok_or(SandboxStoreError::Conflict)?;
        native.cleanup = Some(cleanup.clone());
    }
    Ok(())
}

// formal: open — Select the correct cleanup record and compare it to the complete expected plan. | checks::create_rollback::cleanup_replay_preserves_claim_identity
pub fn validate_cleanup<'a>(
    row: &'a Document,
    kind: MajorOpKind,
    cleanup: Option<&NativePoolCleanup>,
) -> Result<Option<(&'static str, &'a Document)>, SandboxStoreError> {
    let detached_v2 = kind == MajorOpKind::ProvisionSandbox && row.contains_key(DETACHED_AUTHORITY);
    let Some(cleanup) = cleanup else {
        return if kind == MajorOpKind::ClaimPreparedSandbox || detached_v2 {
            Err(SandboxStoreError::Conflict)
        } else {
            Ok(None)
        };
    };
    let (path, recorded) = if kind == MajorOpKind::ClaimPreparedSandbox || detached_v2 {
        let path = PREPARED_CLAIM_CLEANUP;
        (path, row.get_document(path))
    } else {
        (
            "op_create_provider_posts.claim.claim_cleanup",
            row.get_document("op_create_provider_posts")
                .and_then(|posts| posts.get_document("claim"))
                .and_then(|claim| claim.get_document("claim_cleanup")),
        )
    };
    let recorded = recorded.map_err(|_| SandboxStoreError::Conflict)?;
    let expected = mongodb::bson::serialize_to_document(cleanup)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if recorded == &expected {
        Ok(Some((path, recorded)))
    } else {
        Err(SandboxStoreError::Conflict)
    }
}
