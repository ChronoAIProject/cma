#[cfg(test)]
mod tests {
    use super::super::super::*;
    use cma_sandbox_ops::outbox_records::pending_authorization;

    fn authorize_pending(
        row: &Document,
        resource: &DebtResource,
        intent: &PendingIntent,
    ) -> Result<(), WriterError> {
        pending_authorization::authorize_pending(row, resource, intent, super::super::HOME_MARKS)
    }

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
