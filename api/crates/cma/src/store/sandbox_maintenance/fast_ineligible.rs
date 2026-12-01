//! Fail-closed read-only pre-check for inactivity pause admission.
//!
//! `sandbox_maintenance_candidates` includes both `Active` and `Paused`
//! Sandboxes so profile and runtime-update phases can inspect paused ones,
//! and `Phase::IdlePause` visits every returned candidate. When a valid
//! Sandbox is already guaranteed `NotEligible` (e.g., `Paused` or explicit
//! `always_on` under keep-alive-honouring causes), short-circuiting here
//! avoids an aborted multi-document write transaction and child/log reads.

use layer2_core::sandbox::store::SandboxInactivityPauseRequest;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::ReadConcern;

use crate::store::sandbox_mongo::{unsigned, MongoSandboxStore};
use crate::store::sandboxes::read_sandbox;

pub(super) async fn is_fast_ineligible(
    store: &MongoSandboxStore,
    request: &SandboxInactivityPauseRequest,
) -> bool {
    if request.expected_policy_revision.is_some() {
        return false;
    }
    match store
        .sandboxes
        .find_one(doc! { "_id": request.sandbox_id.as_str() })
        .read_concern(ReadConcern::majority())
        .await
    {
        Ok(Some(document)) => document_is_fast_ineligible(&document, request),
        _ => false,
    }
}

fn document_is_fast_ineligible(
    document: &Document,
    request: &SandboxInactivityPauseRequest,
) -> bool {
    if request.expected_policy_revision.is_some() {
        return false;
    }
    let Ok(sandbox) = read_sandbox(document) else {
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

#[cfg(test)]
mod tests {
    use super::document_is_fast_ineligible;
    use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
    use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
    use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::checkpoint_for_agents;
    use crate::store::sandbox_quarantine;
    use crate::store::sandboxes::sandbox_document;
    use layer2_core::ids::SandboxId;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::{InactivityPauseCause, SandboxInactivityPauseRequest};
    use layer2_core::sandbox::{Sandbox, SandboxHomeRecovery, SandboxStatus, TypedFailure};

    const NOW: &str = "2026-11-29T12:00:00Z";

    fn req(
        sandbox_id: &SandboxId,
        cause: InactivityPauseCause,
        expected_policy_revision: Option<u64>,
    ) -> SandboxInactivityPauseRequest {
        SandboxInactivityPauseRequest {
            sandbox_id: sandbox_id.clone(),
            requested_at: NOW.into(),
            pause_after_seconds: if cause == InactivityPauseCause::PlatformSpendStop {
                0
            } else {
                1800
            },
            auto_pause_enabled: true,
            expected_policy_revision,
            cause,
        }
    }

    fn doc_for(sandbox: &Sandbox) -> mongodb::bson::Document {
        let mut document = sandbox_document(sandbox, 1).expect("valid test sandbox document");
        if let Some(lease) = sandbox.operation_lease() {
            document.insert(
                "op_lease",
                mongodb::bson::serialize_to_document(lease).unwrap(),
            );
            document.insert("owner_epoch", 1_i64);
        }
        document
    }

    fn with_operation(mut sandbox: Sandbox, status: SandboxStatus, kind: MajorOpKind) -> Sandbox {
        let at = mongodb::bson::DateTime::parse_rfc3339_str(NOW)
            .unwrap()
            .timestamp_millis();
        let lease = ActiveOpLease::successor(
            sandbox.operation_lease(),
            format!("fixture-{}", sandbox.id),
            kind,
            "fixture-worker".into(),
            at,
        )
        .unwrap();
        let home = native_home(&sandbox.id);
        sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
            home_identity: home.attachment().unwrap().identity().unwrap(),
            source_generation: sandbox.lifecycle.runtime_generation_high_water,
            resume_pause: None,
        }));
        sandbox.lifecycle.home = Some(Box::new(home));
        sandbox.status = status;
        sandbox.hydrate_operation_lease(Some(lease));
        sandbox
    }

    fn idle_active_sandbox(id: &str) -> Sandbox {
        let mut sandbox = active_sandbox(id);
        sandbox.work = layer2_core::sandbox::SandboxWorkState::settled(NOW.into());
        sandbox
    }

    fn paused_sandbox(id: &str) -> Sandbox {
        let mut sandbox = idle_active_sandbox(id);
        sandbox.status = SandboxStatus::Paused;
        sandbox.runtime = None;
        sandbox.lifecycle.checkpoints.latest = Some(checkpoint_for_agents(&[], 1));
        sandbox
    }

    fn sandbox_in_status(status: SandboxStatus) -> Sandbox {
        match status {
            SandboxStatus::Paused => paused_sandbox("fast_skip_paused"),
            SandboxStatus::Reviving => with_operation(
                paused_sandbox("fast_skip_reviving"),
                status,
                MajorOpKind::ReviveSandbox,
            ),
            SandboxStatus::Rotating => with_operation(
                idle_active_sandbox("fast_skip_rotating"),
                status,
                MajorOpKind::UpdateSandboxImage,
            ),
            SandboxStatus::Failed => {
                let mut sandbox = idle_active_sandbox("fast_skip_failed");
                sandbox.status = SandboxStatus::Failed;
                sandbox.runtime = None;
                sandbox.failure = Some(TypedFailure {
                    class: "provider_unavailable".into(),
                    detail: "test failure".into(),
                });
                sandbox
            }
            SandboxStatus::Retired => {
                let mut sandbox = idle_active_sandbox("fast_skip_retired");
                sandbox.status = SandboxStatus::Retired;
                sandbox.retired_at = Some("2026-11-29T11:00:00Z".into());
                sandbox.runtime = None;
                sandbox
            }
            other => {
                let mut sandbox = idle_active_sandbox("fast_skip_status");
                sandbox.status = other;
                if other == SandboxStatus::Provisioning {
                    sandbox.runtime = None;
                }
                sandbox
            }
        }
    }

    #[test]
    fn non_active_non_pausing_sandboxes_short_circuit_unless_policy_revision_pinned() {
        for status in [
            SandboxStatus::Provisioning,
            SandboxStatus::Paused,
            SandboxStatus::Reviving,
            SandboxStatus::Rotating,
            SandboxStatus::Failed,
            SandboxStatus::Retiring,
            SandboxStatus::Retired,
        ] {
            let sandbox = sandbox_in_status(status);
            let document = doc_for(&sandbox);
            for cause in [
                InactivityPauseCause::Inactivity,
                InactivityPauseCause::OperatorInactivity,
                InactivityPauseCause::PlatformSpendStop,
            ] {
                assert!(
                    document_is_fast_ineligible(&document, &req(&sandbox.id, cause, None)),
                    "status={status:?} cause={cause:?} should fast-skip",
                );
                assert!(
                    !document_is_fast_ineligible(&document, &req(&sandbox.id, cause, Some(1))),
                    "status={status:?} cause={cause:?} with pinned policy must fall through",
                );
            }
        }
    }

    #[test]
    fn active_pausing_and_always_on_preserve_exact_transactional_eligibility() {
        let mut active = active_sandbox("fast_skip_active");
        let active_doc = doc_for(&active);
        for cause in [
            InactivityPauseCause::Inactivity,
            InactivityPauseCause::OperatorInactivity,
            InactivityPauseCause::PlatformSpendStop,
        ] {
            assert!(!document_is_fast_ineligible(
                &active_doc,
                &req(&active.id, cause, None),
            ));
        }

        active.profile.always_on = Some(true);
        let always_on_doc = doc_for(&active);
        assert!(document_is_fast_ineligible(
            &always_on_doc,
            &req(&active.id, InactivityPauseCause::Inactivity, None),
        ));
        assert!(document_is_fast_ineligible(
            &always_on_doc,
            &req(&active.id, InactivityPauseCause::OperatorInactivity, None),
        ));
        assert!(!document_is_fast_ineligible(
            &always_on_doc,
            &req(&active.id, InactivityPauseCause::PlatformSpendStop, None),
        ));
        assert!(!document_is_fast_ineligible(
            &always_on_doc,
            &req(&active.id, InactivityPauseCause::Inactivity, Some(2)),
        ));

        let pausing = with_operation(active, SandboxStatus::Pausing, MajorOpKind::PauseSandbox);
        let pausing_doc = doc_for(&pausing);
        assert!(!document_is_fast_ineligible(
            &pausing_doc,
            &req(&pausing.id, InactivityPauseCause::Inactivity, None),
        ));
    }

    #[test]
    fn corrupt_quarantined_or_mismatched_documents_fall_through() {
        let paused = paused_sandbox("fast_skip_corrupt");
        let base_doc = doc_for(&paused);
        let request = req(&paused.id, InactivityPauseCause::Inactivity, None);
        assert!(document_is_fast_ineligible(&base_doc, &request));

        let mut quarantined = base_doc.clone();
        quarantined.insert(sandbox_quarantine::FIELD, "corrupt");
        assert!(!document_is_fast_ineligible(&quarantined, &request));

        let mut negative_seq = base_doc.clone();
        negative_seq.insert("last_seq", -1_i64);
        assert!(!document_is_fast_ineligible(&negative_seq, &request));

        let mut missing_seq = base_doc.clone();
        missing_seq.remove("last_seq");
        assert!(!document_is_fast_ineligible(&missing_seq, &request));

        let mut negative_fence = base_doc.clone();
        negative_fence.insert("desktop_activity_fence", -1_i64);
        assert!(!document_is_fast_ineligible(&negative_fence, &request));

        let mut bad_fence_type = base_doc.clone();
        bad_fence_type.insert("desktop_activity_fence", "0");
        assert!(!document_is_fast_ineligible(&bad_fence_type, &request));

        let mut valid_int32_fence = base_doc.clone();
        valid_int32_fence.insert("desktop_activity_fence", 4_i32);
        assert!(document_is_fast_ineligible(&valid_int32_fence, &request));

        let other_id = SandboxId("sbx_other_identity".into());
        assert!(!document_is_fast_ineligible(
            &base_doc,
            &req(&other_id, InactivityPauseCause::Inactivity, None),
        ));
    }
}
