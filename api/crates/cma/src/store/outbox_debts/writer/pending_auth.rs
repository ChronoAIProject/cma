//! Authorization matrix for `OutboxDebtStore::upsert_pending`.

use super::{require_lease, CREATE_KINDS, RETIRE_KIND};
use crate::store::outbox_debts::{DebtResource, HomeReleaseTarget, PendingIntent, WriterError};
use cma_sandbox_ops::outbox_settlement_rules::failed_home_dispatch;
use mongodb::bson::Document;

const REVIVE_KIND: &[&str] = &["revive_sandbox"];

pub(super) fn authorize_pending(
    row: &Document,
    resource: &DebtResource,
    intent: &PendingIntent,
) -> Result<(), WriterError> {
    match (resource, intent) {
        (DebtResource::Sandbox(id), PendingIntent::HomeReleaseGroup(targets))
            if row.get_str("status").ok() == Some("failed") =>
        {
            use crate::store::sandbox_admission::atomic_create::{
                single_home_dispatch, HOME_DISPATCH, HOME_SINGLE_SEND_ORIGIN,
            };
            require_lease(row, &["failed"], &["provision_sandbox"], "fencing_rollback")?;
            let [HomeReleaseTarget::Dispatched(original)] = targets.as_slice() else {
                return Err(WriterError::Superseded);
            };
            let marker = single_home_dispatch(original.marker()?);
            let release = row
                .get_document("owner_slot_release_origin")
                .map_err(|_| WriterError::Superseded)?;
            if !failed_home_dispatch(
                original.request.sandbox_id == id.as_str(),
                release.get_str("op_id").ok() == Some(original.operation_id.as_str()),
                release.get_i64("op_fence").ok() == i64::try_from(original.origin_fence).ok(),
                row.get_document(HOME_DISPATCH).ok() == Some(&marker),
                row.get_document(HOME_SINGLE_SEND_ORIGIN).ok() == Some(&marker),
            ) {
                return Err(WriterError::Superseded);
            }
        }
        (
            DebtResource::Sandbox(_),
            PendingIntent::HomeStorageRelease(_) | PendingIntent::HomeReservationRelease(_),
        ) if row.get_str("status").ok() == Some("failed") => {
            require_lease(row, &["failed"], CREATE_KINDS, "fencing_rollback")?;
        }
        (DebtResource::Sandbox(_), PendingIntent::CredentialRevoke(_))
            if row.get_str("status").ok() == Some("paused") =>
        {
            require_lease(row, &["paused"], REVIVE_KIND, "fencing_rollback")?;
            if !matches!(
                row.get_str("op_rollback_cause").ok(),
                Some("deadline" | "effect_refused")
            ) || row
                .get_str("op_revive_rollback_sha256")
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                return Err(WriterError::Superseded);
            }
        }
        (DebtResource::Sandbox(_), _) => {
            require_lease(row, &["retiring"], RETIRE_KIND, "executing")?;
        }
        (DebtResource::Workspace(_), PendingIntent::ChannelUnbind(_)) => {
            require_lease(
                row,
                &["removing", "removed"],
                &["remove_workspace"],
                "executing",
            )?;
        }
        (DebtResource::Agent(_), PendingIntent::ChannelUnbind(_)) => {
            require_lease(
                row,
                &["deleting", "deleted"],
                &["delete_agent"],
                "executing",
            )?;
        }
        _ => return Err(WriterError::Invalid("debt kind for origin resource")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::outbox_debts::{CredentialTarget, UnbindTarget};
    use layer2_core::SandboxId;
    use mongodb::bson::doc;

    fn credential_intent() -> PendingIntent {
        PendingIntent::CredentialRevoke(vec![CredentialTarget::Mint {
            mint_op_id: "mint_00000000-0000-4000-8000-000000000001".into(),
            provider_identity: "a".repeat(64),
            request_digest: "b".repeat(64),
        }])
    }

    #[test]
    fn revive_rollback_paused_sandbox_authorizes_credential_revoke_only() {
        let resource = DebtResource::Sandbox(SandboxId("sbx_revive".into()));
        let paused_rollback = doc! {
            "status": "paused",
            "op_lease": {"op_kind": "revive_sandbox", "phase": "fencing_rollback"},
            "op_rollback_cause": "deadline",
            "op_revive_rollback_sha256": "c".repeat(64),
        };
        authorize_pending(&paused_rollback, &resource, &credential_intent()).unwrap();

        // Non-credential intents on paused revive rollback must stay rejected.
        let unbind = PendingIntent::ChannelUnbind(vec![UnbindTarget {
            channel_id: "chn_1".into(),
            connection_ref: "conn_1".into(),
            binding_id: "bnd_1".into(),
            version: 1,
        }]);
        assert!(matches!(
            authorize_pending(&paused_rollback, &resource, &unbind),
            Err(WriterError::Superseded)
        ));

        // Wrong phase, wrong op_kind, or missing rollback proof must stay rejected.
        for bad_row in [
            doc! {
                "status": "paused",
                "op_lease": {"op_kind": "revive_sandbox", "phase": "executing"},
                "op_rollback_cause": "deadline",
                "op_revive_rollback_sha256": "c".repeat(64),
            },
            doc! {
                "status": "paused",
                "op_lease": {"op_kind": "pause_sandbox", "phase": "fencing_rollback"},
                "op_rollback_cause": "deadline",
                "op_revive_rollback_sha256": "c".repeat(64),
            },
            doc! {
                "status": "paused",
                "op_lease": {"op_kind": "revive_sandbox", "phase": "fencing_rollback"},
                "op_rollback_cause": "deadline",
            },
            doc! {
                "status": "paused",
                "op_lease": {"op_kind": "revive_sandbox", "phase": "fencing_rollback"},
                "op_revive_rollback_sha256": "c".repeat(64),
            },
            doc! {
                "status": "failed",
                "op_lease": {"op_kind": "provision_sandbox", "phase": "fencing_rollback"},
            },
        ] {
            assert!(matches!(
                authorize_pending(&bad_row, &resource, &credential_intent()),
                Err(WriterError::Superseded)
            ));
        }
    }
}
