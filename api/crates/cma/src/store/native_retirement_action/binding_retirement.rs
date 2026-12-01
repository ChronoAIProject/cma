//! Seal a Binding's exact Sandbox in the transaction that verifies its custody.
use super::*;
use crate::store::sandbox_transactions::atomic_retire::Parent;
use layer2_core::sandbox::{store::BindingSandboxRetirement, SandboxStatus};

#[cfg(test)]
mod tests;

impl MongoSandboxStore {
    pub(in crate::store) async fn retire_bound_sandbox(
        &self,
        request: &BindingSandboxRetirement,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<Sandbox, SandboxStoreError> {
        let now_ms = mongodb::bson::DateTime::parse_rfc3339_str(&request.requested_at)
            .map_err(|_| SandboxStoreError::InvalidTransaction("invalid retirement timestamp"))?
            .timestamp_millis();
        let member = self
            .agent_manager_instance()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "binding retirement has no manager identity",
            ))?
            .to_owned();
        let write_store = self.clone();
        let read_store = self.clone();
        let scoped = request.clone();
        let outcome = self
            .retirement_transaction(
                async move |session| {
                    write_store
                        .seal_binding_retirement_in(session, &scoped, &member, now_ms)
                        .await
                },
                async move |outcome| read_store.confirm_retirement_seal(outcome, None).await,
            )
            .await?;
        if matches!(
            outcome,
            RetirementOutcome::Sealed(_) | RetirementOutcome::Replayed(_)
        ) {
            wake(&request.sandbox.id, &outcome);
        }
        self.read_confirmed_retirement_parent(&outcome).await
    }

    async fn seal_binding_retirement_in(
        &self,
        session: &mut ClientSession,
        expected: &BindingSandboxRetirement,
        member: &str,
        now_ms: i64,
    ) -> Result<RetirementOutcome, ApplyError> {
        let sandbox = &expected.sandbox;
        let actual = Parent::load(self, session, &sandbox.id, &sandbox.owner)
            .await?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        if matches!(
            actual.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        ) {
            // A replay must observe the same Binding operation's seal.
            if actual
                .lease
                .as_ref()
                .is_none_or(|lease| lease.op_id != expected.operation_id)
            {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
        } else if actual.aggregate != *sandbox {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        self.fence_binding_retirement_in(expected, &actual.aggregate, session)
            .await?;
        let request = RetireRequest {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: &expected.operation_id,
            member,
            now_ms,
        };
        seal_in_transaction(self, session, &request).await
    }
}
