use layer2_core::sandbox::{
    financial_admission::hold::HoldResult,
    store::{
        SandboxLifecycleCommand, SandboxLifecycleCommandKind, SandboxLifecycleCommandResult,
        SandboxStore, SandboxStoreError,
    },
    Sandbox, SandboxReviveCause, SandboxStatus,
};
use mongodb::bson::Document;

use crate::store::sandbox_mongo::MongoSandboxStore;

use super::command::LifecycleAdmission;

pub(super) const CAUSE: &str = "financial";

#[cfg(test)]
#[path = "financial/tests.rs"]
mod tests;

pub(super) fn admission_allowed(
    sandbox: &Sandbox,
    command: &SandboxLifecycleCommand,
    row: &Document,
    authority: LifecycleAdmission<'_, '_>,
) -> bool {
    let hold = sandbox.lifecycle.financial_hold.as_deref();
    if let LifecycleAdmission::Financial(operation_id) = authority {
        let Some(hold) = hold else { return false };
        if row.contains_key(crate::store::account_erasure::sandbox_claims::FIELD)
            || hold
                .intent()
                .delivery_key()
                .as_ref()
                .is_none_or(|key| key.as_str() != operation_id)
            || !hold.intent().matches_target(sandbox)
        {
            return false;
        }
        return match command.kind {
            SandboxLifecycleCommandKind::Pause { .. } => hold.restricted(),
            SandboxLifecycleCommandKind::Revive { .. } => {
                financial_pause(sandbox, row)
                    && !row.contains_key("op_runtime_transition_permit")
                    && !hold.restricted()
                    && sandbox.can_cancel_pause()
            }
        };
    }
    if let SandboxLifecycleCommandKind::Revive { cause } = command.kind {
        return revive_allowed(sandbox, row, cause);
    }
    true
}

pub(super) fn release_followup_on_pause(
    sandbox: &mut Sandbox,
    fields: &mut Document,
    cause: super::RetainedPauseCause<'_>,
) {
    if matches!(cause, super::RetainedPauseCause::Financial)
        && sandbox.lifecycle.pending_followup_update.take().is_some()
    {
        fields.insert("pending_followup_update", mongodb::bson::Bson::Null);
    }
}

pub(super) fn revive_allowed(sandbox: &Sandbox, row: &Document, cause: SandboxReviveCause) -> bool {
    !sandbox.has_financial_hold()
        && (!financial_pause(sandbox, row)
            || (sandbox.status == SandboxStatus::Paused
                && cause == SandboxReviveCause::ExplicitRequest))
}

pub(super) fn financial_pause(sandbox: &Sandbox, row: &Document) -> bool {
    row.get_str("op_pause_cause").ok() == Some(CAUSE)
        && sandbox.operation_lease().is_some_and(|lease| {
            lease.op_kind == layer2_core::sandbox::lifecycle::MajorOpKind::PauseSandbox
        })
        && matches!(
            sandbox.status,
            SandboxStatus::Pausing | SandboxStatus::Paused
        )
}

pub(super) fn forward_permit_allowed(
    sandbox: &Sandbox,
    row: &Document,
    action: layer3_adapter::RuntimeTransitionAction,
) -> bool {
    use layer3_adapter::RuntimeTransitionAction;
    let hold = sandbox.lifecycle.financial_hold.as_deref();
    match action {
        RuntimeTransitionAction::Suspend if financial_pause(sandbox, row) => {
            hold.is_some_and(|hold| hold.restricted() && hold.intent().matches_target(sandbox))
        }
        RuntimeTransitionAction::Resume => !sandbox.has_financial_hold(),
        _ => true,
    }
}

impl MongoSandboxStore {
    pub(crate) async fn reconcile_financial_lifecycle(&self, sandbox: &Sandbox) -> HoldResult {
        let Some(hold) = sandbox.lifecycle.financial_hold.as_deref() else {
            return HoldResult::Superseded;
        };
        let Some(operation) = hold.intent().delivery_key() else {
            return HoldResult::Superseded;
        };
        let timestamp = layer2_core::now_rfc3339();
        let command = match (hold.restricted(), sandbox.status) {
            (true, SandboxStatus::Active) => SandboxLifecycleCommand::pause(
                sandbox.id.clone(),
                sandbox.owner.clone(),
                timestamp,
                Some("Sandbox compute paused due to funding".into()),
            ),
            (false, SandboxStatus::Pausing) => SandboxLifecycleCommand::revive(
                sandbox.id.clone(),
                sandbox.owner.clone(),
                timestamp,
                SandboxReviveCause::ExplicitRequest,
            ),
            (
                true,
                SandboxStatus::Provisioning | SandboxStatus::Reviving | SandboxStatus::Rotating,
            ) => {
                return HoldResult::Retryable;
            }
            _ => return HoldResult::AlreadyApplied,
        }
        .at_revision(sandbox.revision);
        match self
            .commit_lifecycle_command(
                sandbox,
                &command,
                LifecycleAdmission::Financial(operation.as_str()),
            )
            .await
        {
            Ok(SandboxLifecycleCommandResult::Accepted(outcome)) => HoldResult::Accepted {
                operation_id: outcome
                    .sandbox
                    .operation_lease()
                    .map_or_else(|| operation.to_string(), |lease| lease.op_id.clone()),
            },
            Ok(SandboxLifecycleCommandResult::NotEligible(_)) if !hold.restricted() => {
                // A different pause or one with a committed provider permit
                // owns the transition. Clearing finance leaves that work intact.
                HoldResult::AlreadyApplied
            }
            Ok(SandboxLifecycleCommandResult::NotEligible(_)) => HoldResult::Superseded,
            Err(SandboxStoreError::Conflict | SandboxStoreError::NotFound) => {
                match self.get_sandbox(&sandbox.id).await {
                    Ok(Some(current))
                        if current.lifecycle.financial_hold == sandbox.lifecycle.financial_hold
                            && hold.intent().matches_target(&current) =>
                    {
                        HoldResult::Retryable
                    }
                    Ok(_) => HoldResult::Superseded,
                    Err(error) => {
                        tracing::warn!(sandbox_id = %sandbox.id, %error,
                            "Financial hold custody could not be rechecked");
                        HoldResult::Retryable
                    }
                }
            }
            Err(error) => {
                tracing::warn!(sandbox_id = %sandbox.id, operation = %operation, %error,
                    "Financial lifecycle admission remains pending");
                HoldResult::Retryable
            }
        }
    }
}
