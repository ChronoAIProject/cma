//! Bind pending compensation debt authorization to the original BSON row.

use super::{reference_resource, require_lease};
use crate::store::{
    outbox_debts::{DebtResource, DispatchedHome, HomeReleaseTarget, PendingIntent, WriterError},
    sandbox_admission::atomic_create::{
        single_home_dispatch, HOME_DISPATCH, HOME_SINGLE_SEND_ORIGIN,
    },
};
use cma_sandbox_ops::{
    outbox_pending_authorization::{authorize_pending as check_pending, PendingAuthorizationPort},
    outbox_pending_authorization_rules::{
        PendingDebtIntent, PendingHomeOrigin, PendingHomeRelease,
    },
};
use mongodb::bson::Document;

// formal: no decision — Project the original resource and debt variant for Sandbox Ops.
pub(super) fn authorize_pending(
    row: &Document,
    resource: &DebtResource,
    intent: &PendingIntent,
) -> Result<(), WriterError> {
    let kind = match intent {
        PendingIntent::CredentialRevoke(_) => PendingDebtIntent::Credential,
        PendingIntent::ChannelUnbind(_) => PendingDebtIntent::Channel,
        PendingIntent::HomeStorageRelease(_) => PendingDebtIntent::Home,
        PendingIntent::HomeReservationRelease(_) => PendingDebtIntent::HomeReservation,
        PendingIntent::HomeReleaseGroup(_) => PendingDebtIntent::HomeGroup,
    };
    check_pending(
        &PendingRow { row, intent },
        reference_resource(resource),
        kind,
    )
}

struct PendingRow<'a> {
    row: &'a Document,
    intent: &'a PendingIntent,
}

impl PendingAuthorizationPort for PendingRow<'_> {
    type Error = WriterError;
    type Dispatch = DispatchedHome;

    // formal: no decision — Read the original status without introducing a new parse error.
    fn status(&self) -> Option<&str> {
        self.row.get_str("status").ok()
    }

    // formal: no decision — Use the original lease validator and its original error order.
    fn require_lease(
        &self,
        statuses: &[&str],
        operations: &[&str],
        phase: &str,
    ) -> Result<(), WriterError> {
        require_lease(self.row, statuses, operations, phase)
    }

    // formal: no decision — Preserve the order, target count and exact dispatched payloads.
    fn grouped_targets(&self) -> Vec<Option<&DispatchedHome>> {
        let PendingIntent::HomeReleaseGroup(targets) = self.intent else {
            return Vec::new();
        };
        targets
            .iter()
            .map(|target| match target {
                HomeReleaseTarget::Dispatched(target) => Some(target.as_ref()),
                HomeReleaseTarget::Confirmed(_) | HomeReleaseTarget::Reservation(_) => None,
            })
            .collect()
    }

    // formal: no decision — Borrow the actual dispatch Sandbox, operation and accepted fence.
    fn home_origin<'a>(&self, target: &'a DispatchedHome) -> PendingHomeOrigin<'a> {
        PendingHomeOrigin {
            sandbox: &target.request.sandbox_id,
            operation: &target.operation_id,
            fence: target.origin_fence,
        }
    }

    // formal: no decision — Use the original signed allocation marker and single-post formatter.
    fn original_marker(&self, target: &DispatchedHome) -> Result<Document, WriterError> {
        Ok(single_home_dispatch(target.marker()?))
    }

    // formal: no decision — Read the original release document and exact BSON field types.
    fn release(&self) -> Result<PendingHomeRelease<'_>, WriterError> {
        let release = self
            .row
            .get_document("owner_slot_release_origin")
            .map_err(|_| WriterError::Superseded)?;
        Ok(PendingHomeRelease {
            operation: release.get_str("op_id").ok(),
            fence: release.get_i64("op_fence").ok(),
        })
    }

    // formal: no decision — Borrow both original observed dispatch documents.
    fn stored_markers(&self) -> [Option<&Document>; 2] {
        [
            self.row.get_document(HOME_DISPATCH).ok(),
            self.row.get_document(HOME_SINGLE_SEND_ORIGIN).ok(),
        ]
    }

    // formal: no decision — Read the original rollback cause.
    fn revive_cause(&self) -> Option<&str> {
        self.row.get_str("op_rollback_cause").ok()
    }

    // formal: no decision — Read the original rollback digest string.
    fn revive_digest(&self) -> Option<&str> {
        self.row.get_str("op_revive_rollback_sha256").ok()
    }

    // formal: no decision — Return the existing failed authority error.
    fn superseded(&self) -> WriterError {
        WriterError::Superseded
    }

    // formal: no decision — Return the existing unsupported resource/intent error.
    fn invalid_kind(&self) -> WriterError {
        WriterError::Invalid("debt kind for origin resource")
    }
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
