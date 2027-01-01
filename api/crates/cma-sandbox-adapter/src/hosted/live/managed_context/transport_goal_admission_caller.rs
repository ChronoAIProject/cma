use super::HostedContextRefresh;
use crate::hosted::live::retained_json::JsonFrame;
use crate::ingress_budget::{
    AdmissionRefusal, AdmittedError, AdmittedOperation, AllocationPlan, IngressClass,
    IngressOwnershipPolicy,
};
use crate::managed_context_admitted_transport::complete_owned;

use crate::managed_context_goal::GOAL_SCRIPT as SCRIPT;
use crate::hosted_managed_context_policy::{managed_goal_decode_error, managed_goal_identity_bytes};

// formal: no decision — Construct the original retained goal inspection refusal.
fn invalid() -> AdmissionRefusal {
    AdmissionRefusal::InvalidPlan {
        phase: "retained goal inspection",
    }
}

impl HostedContextRefresh {
    // formal: no decision — Forward the original session and policy with the soft inspection mode.
    pub(in crate::hosted::live) fn transport_goal_absent_admitted<'a>(
        &'a self,
        session: &'a str,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, bool>, AdmittedError> {
        self.inspect_transport_goal_admitted(session, policy, false)
    }

    // formal: no decision — Forward the original session and policy with the strict inspection mode.
    pub(in crate::hosted::live) fn transport_goal_absent_strict_admitted<'a>(
        &'a self,
        session: &'a str,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, bool>, AdmittedError> {
        self.inspect_transport_goal_admitted(session, policy, true)
    }

    // formal: blocked — Inspect the admitted retained goal with the original runtime, session and custody. | Counted provider operations and JSON decoding | Preserve the pre-read, goal command, strict decode refusal, exact receipt and stable second read. | hosted::live::managed_context::transport_goal_admission::tests::strict_goal_inspection_preserves_status_errors_and_malformed_output_category
    fn inspect_transport_goal_admitted<'a>(
        &'a self,
        session: &'a str,
        policy: &IngressOwnershipPolicy,
        strict: bool,
    ) -> Result<AdmittedOperation<'a, bool>, AdmittedError> {
        self.require_owner(policy)?;
        let plan = crate::managed_context_admitted_goal::GoalInput::new(
            &self.0.path,
            session,
        )
        .ok_or_else(invalid)?;
        let (home_bytes, input_bytes) = plan.reserved_bytes();
        let identity_bytes = managed_goal_identity_bytes(
            strict, self.0.identity.sandbox_id.len(), self.0.identity.home_identity.len(),
        ).ok_or_else(invalid)?;
        let owned_policy = policy.clone();
        AdmittedOperation::from_owned(
            policy,
            IngressClass::Data,
            AllocationPlan::checked(
                "retained goal command",
                &[
                    home_bytes,
                    input_bytes,
                    "/usr/bin/python3".len(),
                    3 * size_of::<String>(),
                    "-I-c".len(),
                    SCRIPT.len(),
                    identity_bytes,
                    identity_bytes,
                    if strict {
                        "runtime status does not prove the requested identity".len()
                    } else {
                        0
                    },
                ],
            )?,
            move |scope| async move {
                let policy = owned_policy;
                let before = if strict {
                    self.instruction_status_owned(&scope, &policy)
                        .await?
                        .map(Some)
                } else {
                    self.ready_status_admitted(&policy)?.await?
                };
                if before.is_none() {
                    return Ok(scope.initialize_owned(|| false));
                }
                let command = plan.command_in_scope(&scope).map_err(|_| invalid())?;
                let source = self.0.backend.run_recovery_command_admitted(
                    &self.0.handle,
                    command,
                    &policy,
                )?;
                let output = complete_owned(
                    Ok(source),
                    |source| source.belongs_to(&policy),
                    |value| value.belongs_to(&policy),
                    || invalid().into(),
                    || invalid().into(),
                )
                .await?;
                let result = JsonFrame::decode_admitted(&output, &policy)
                    .map_err(|error| managed_goal_decode_error(strict, error))?;
                let valid = super::goal_receipt_matches(&result, session);
                if !valid {
                    return Ok(scope.initialize_owned(|| false));
                }
                let after = if strict {
                    self.instruction_status_owned(&scope, &policy)
                        .await?
                        .map(Some)
                } else {
                    self.ready_status_admitted(&policy)?.await?
                };
                Ok(scope.initialize_owned(|| {
                    crate::hosted_managed_context_policy::managed_goal_stable(
                        valid,
                        Some(*after == *before),
                    )
                }))
            },
        )
    }
}

#[cfg(test)]
#[path = "transport_goal_admission_tests.rs"]
mod tests;
