use super::HostedContextRefresh;
use crate::hosted::{retained_json::JsonFrame, RuntimeRecoveryCommand};
use crate::ingress_budget::{
    AdmissionRefusal, AdmittedError, AdmittedOperation, AllocationPlan, IngressClass,
    IngressOwnershipPolicy,
};
use cma_sandbox_adapter::managed_context_admitted_transport::complete_owned;

const SCRIPT: &str = include_str!("transport_goal.py");

fn invalid() -> AdmissionRefusal {
    AdmissionRefusal::InvalidPlan {
        phase: "retained goal inspection",
    }
}

impl HostedContextRefresh {
    pub(in crate::hosted) fn transport_goal_absent_admitted<'a>(
        &'a self,
        session: &'a str,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, bool>, AdmittedError> {
        self.inspect_transport_goal_admitted(session, policy, false)
    }

    pub(in crate::hosted) fn transport_goal_absent_strict_admitted<'a>(
        &'a self,
        session: &'a str,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, bool>, AdmittedError> {
        self.inspect_transport_goal_admitted(session, policy, true)
    }

    fn inspect_transport_goal_admitted<'a>(
        &'a self,
        session: &'a str,
        policy: &IngressOwnershipPolicy,
        strict: bool,
    ) -> Result<AdmittedOperation<'a, bool>, AdmittedError> {
        self.require_owner(policy)?;
        let plan = cma_sandbox_adapter::managed_context_admitted_goal::GoalInput::new(
            &self.0.path,
            session,
        )
        .ok_or_else(invalid)?;
        let (home_bytes, input_bytes) = plan.reserved_bytes();
        let identity_bytes = if strict {
            self.0
                .identity
                .sandbox_id
                .len()
                .checked_add(self.0.identity.home_identity.len())
                .ok_or_else(invalid)?
        } else {
            0
        };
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
                let input = plan.encode().map_err(|_| invalid())?;
                let command = scope.initialize_owned(|| RuntimeRecoveryCommand {
                    program: "/usr/bin/python3".into(),
                    args: vec!["-I".into(), "-c".into(), SCRIPT.into()],
                    input,
                });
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
                let result = JsonFrame::decode_admitted(&output, &policy).map_err(|error| {
                    if strict
                        && matches!(
                            error.refusal(),
                            Some(AdmissionRefusal::InvalidPlan {
                                phase: "admitted source JSON"
                            })
                        )
                    {
                        AdmittedError::Unsupported(
                            "retained native goal state does not permit transport refresh",
                        )
                    } else {
                        error
                    }
                })?;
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
                    cma_sandbox_adapter::hosted_managed_context_policy::managed_goal_stable(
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
