//! Decode projected and full Sandbox summaries with the existing application readers.

use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};
use mongodb::bson::Document;

pub(super) fn read_summary_sandbox(row: &mut Document) -> Result<Sandbox, SandboxStoreError> {
    cma_core_store::sandbox_summary_projection::read_summary_sandbox(
        row,
        crate::store::sandboxes::read_sandbox,
        crate::store::sandbox_quarantine::contains,
        crate::store::work_schema::require,
        crate::store::work_schema::hydrate_sandbox_operation,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_core_store::sandbox_summary_projection::{
        projected_root_document, root_projection_stage,
    };
    use layer2_core::sandbox::SandboxStatus;
    use mongodb::bson::{doc, Bson};

    fn valid_projected_row() -> Document {
        doc! {
            "_id": "sbx_proj_1",
            "document_schema_version": 3_i64,
            "owner": "owner-a",
            "name": "research-box",
            "status": "active",
            "runtime_version": "ghcr.io/example/runtime@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "updated_at": "2026-12-07T18:00:00Z",
            "retired_at": Bson::Null,
            "revision": 4_i64,
            "work_pending": false,
            "work_ready_at": "2026-12-07T18:00:00Z",
            "work_lease_expires_at": Bson::Null,
            "owner_slot_released": false,
            "record": {
                "id": "sbx_proj_1",
                "owner": "owner-a",
                "name": "research-box",
                "profile": {
                    "id": "sbp_1",
                    "revision": 2_i32,
                    "always_on": true,
                },
                "status": "active",
                "runtime": {
                    "runtime_version": "ghcr.io/example/runtime@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                },
                "credential": {
                    "reaches": ["chrono-llm-public"],
                    "key_generation": 1_i64,
                    "delivered": false,
                    "revoke_debt": [],
                    "sign_in": "not_required",
                },
                "work": {
                    "ready_at": "2026-12-07T18:00:00Z",
                },
                "limits": {
                    "max_workspaces": 4_i32,
                    "max_agents_per_workspace": 4_i32,
                },
                "lifecycle": {},
                "last_activity_at": "2026-12-07T18:00:00Z",
                "created_at": "2026-12-07T17:00:00Z",
                "updated_at": "2026-12-07T18:00:00Z",
                "revision": 4_i64,
            },
        }
    }

    #[test]
    fn projected_summary_decodes_required_fields_without_heavy_payloads() {
        let mut row = valid_projected_row();
        let sandbox = read_summary_sandbox(&mut row).expect("projected summary row");
        assert_eq!(sandbox.id.as_str(), "sbx_proj_1");
        assert_eq!(sandbox.owner.as_str(), "owner-a");
        assert_eq!(sandbox.name, "research-box");
        assert_eq!(sandbox.status, SandboxStatus::Active);
        assert_eq!(sandbox.profile.id.as_str(), "sbp_1");
        assert_eq!(sandbox.profile.revision, 2);
        assert_eq!(sandbox.profile.always_on, Some(true));
        assert_eq!(
            sandbox
                .runtime
                .as_ref()
                .map(|runtime| runtime.runtime_version.as_str()),
            Some("ghcr.io/example/runtime@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(sandbox.limits.max_workspaces, 4);
        assert_eq!(sandbox.limits.max_agents_per_workspace, 4);
        assert_eq!(sandbox.revision, 4);
    }

    #[test]
    fn projected_summary_fails_closed_on_mismatched_or_quarantined_rows() {
        let mut quarantined = valid_projected_row();
        quarantined.insert("retained_sandbox_quarantine", doc! { "reason": "bad" });
        assert!(matches!(
            read_summary_sandbox(&mut quarantined),
            Err(SandboxStoreError::Corrupt(_))
        ));

        let mut unknown_schema = valid_projected_row();
        unknown_schema.insert("document_schema_version", 999_i64);
        assert!(matches!(
            read_summary_sandbox(&mut unknown_schema),
            Err(SandboxStoreError::Corrupt(_))
        ));

        let mut status_mismatch = valid_projected_row();
        status_mismatch.insert("status", "paused");
        assert!(matches!(
            read_summary_sandbox(&mut status_mismatch),
            Err(SandboxStoreError::Corrupt(_))
        ));

        let mut owner_mismatch = valid_projected_row();
        owner_mismatch.insert("owner", "owner-b");
        assert!(matches!(
            read_summary_sandbox(&mut owner_mismatch),
            Err(SandboxStoreError::Corrupt(_))
        ));

        let mut paused_with_runtime = valid_projected_row();
        paused_with_runtime.insert("status", "paused");
        paused_with_runtime
            .get_document_mut("record")
            .unwrap()
            .insert("status", "paused");
        assert!(matches!(
            read_summary_sandbox(&mut paused_with_runtime),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }

    #[test]
    fn root_projection_omits_heavy_fields_and_preserves_full_root_fallback_for_rotation() {
        let projected = projected_root_document();
        for omitted in [
            "warm_pool_v2_detached_authority",
            "warm_pool_v2_claim_guard",
            "op_terminal_result",
            "channel_retirement_finalization",
        ] {
            assert!(!projected.contains_key(omitted), "must omit {omitted}");
        }
        let stage = root_projection_stage().to_string();
        assert!(stage.contains("\"rotating\""));
        assert!(stage.contains("$op_key_access.state"));
        assert!(stage.contains("revive_sandbox"));
        assert!(stage.contains("\"update_sandbox_image\""));
        assert!(stage.contains("\"fencing_rollback\""));
        assert!(!stage.contains("record.profile.content"));
        assert!(!stage.contains("record.lifecycle.home"));
    }
}
