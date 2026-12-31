//! Pinned provider recovery; no command, path, or process identity comes from HTTP.
use cma_runtime_wire::byte_sink::digest_matches;
use cma_sandbox_adapter::{
    codex_recovery::{
        checked_command_input, checked_histories, checked_inspection, checked_quiescence_input,
        plan_digest, recovery_input, RECOVERY_SCRIPT,
    },
    codex_recovery_policy::{
        codex_recovery_boot_status, codex_recovery_nonexecuting_identity, codex_recovery_quiesced,
        codex_recovery_reply, CodexNonexecutingIdentity, CodexRecoveryBootStatus,
        CodexRecoveryReason, CodexRecoveryReply,
    },
};
use serde_json::{json, Value};

#[cfg(test)]
use cma_sandbox_adapter::{
    codex_recovery::RECOVERY_LIMIT as LIMIT, codex_recovery_policy::codex_recovery_reason,
};

use crate::hosted::{NonexecutingRuntimeProof, RuntimeRecoveryCommand};
use crate::{
    AdapterError, NonexecutingRecoveryVerification, Result, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeObservation, RuntimeRecovery, RuntimeRecoveryInspection, RuntimeRecoveryInspectionError,
    RuntimeRecoveryInspectionRequest, RuntimeRecoveryQuiescence, RuntimeRecoveryQuiescenceRequest,
    SandboxAdapter,
};

use super::CodexAdapter;
use crate::recovery_diagnostics::{Observation, Reason, Stage};

use cma_sandbox_adapter::recovery_refusal_code as refusal_code;

#[async_trait::async_trait]
impl RuntimeRecovery for CodexAdapter {
    async fn observe_runtime(&self, handle: &RuntimeHandle) -> Result<Option<RuntimeObservation>> {
        self.hosted.observe_runtime_exact(handle).await
    }

    async fn inspect_idle_reopen(
        &self,
        request: &RuntimeRecoveryInspectionRequest,
    ) -> Result<RuntimeRecoveryInspection> {
        self.verify_recovery_identity(request).await?;
        let mut input = recovery_input(request)?;
        input["action"] = json!("inspect_idle");
        let output = self.provider_recovery_command(request, &input).await?;
        self.verify_recovery_identity(request).await?;
        checked_inspection(request, &input, output).map_err(Into::into)
    }

    async fn inspect_nonexecuting_recovery(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeRecoveryInspection>> {
        let Some(proof) = self.hosted.inspect_nonexecuting_runtime(request).await? else {
            return Ok(None);
        };
        let provider_plan = serde_json::to_value(proof).map_err(|_| invalid())?;
        Ok(Some(RuntimeRecoveryInspection {
            provider_plan_sha256: plan_digest(&provider_plan)?,
            provider_plan,
            histories: vec![],
            runtime_process_absent: true,
        }))
    }

    async fn verify_nonexecuting_recovery(
        &self,
        request: &NonexecutingRecoveryVerification,
    ) -> Result<()> {
        let proof = self.fresh_nonexecuting_proof(request).await?;
        self.hosted
            .verify_nonexecuting_runtime(&request.source, &proof)
            .await
    }

    async fn suspend_nonexecuting_recovery(
        &self,
        request: &NonexecutingRecoveryVerification,
        permit: &crate::RuntimeTransitionPermit,
    ) -> Result<()> {
        let proof = self.fresh_nonexecuting_proof(request).await?;
        self.hosted
            .suspend_nonexecuting_runtime(&request.source, &proof, permit)
            .await
    }

    async fn inspect_recovery(
        &self,
        request: &RuntimeRecoveryInspectionRequest,
    ) -> std::result::Result<RuntimeRecoveryInspection, RuntimeRecoveryInspectionError> {
        self.verify_recovery_identity(request).await?;
        let input = recovery_input(request).map_err(AdapterError::from)?;
        let output = self.provider_recovery_command(request, &input).await?;
        self.verify_recovery_identity(request).await?;
        Observation::new(Stage::History)
            .adapter(
                checked_inspection(request, &input, output).map_err(Into::into),
                Reason::CorruptHistory,
            )
            .map_err(Into::into)
    }

    async fn quiesce_recovery(
        &self,
        request: &RuntimeRecoveryQuiescenceRequest,
    ) -> Result<RuntimeRecoveryQuiescence> {
        self.verify_recovery_identity(&request.source).await?;
        let input = checked_quiescence_input(request)?;
        let output = self
            .provider_recovery_command(&request.source, &input)
            .await?;
        self.verify_recovery_identity(&request.source).await?;
        if !codex_recovery_quiesced(
            output["status"].as_str(),
            &request.provider_plan_sha256,
            output["planSha256"].as_str(),
        ) {
            return Err(AdapterError::Unavailable(
                "original conversation quiescence is not yet proved; home retained".into(),
            ));
        }
        Ok(RuntimeRecoveryQuiescence {
            histories: checked_histories(&request.source, &output["histories"])?,
        })
    }
}

impl CodexAdapter {
    async fn fresh_nonexecuting_proof(
        &self,
        request: &NonexecutingRecoveryVerification,
    ) -> Result<NonexecutingRuntimeProof> {
        if !digest_matches(
            &request.provider_plan_sha256,
            &plan_digest(&request.provider_plan)?,
        ) {
            return Err(invalid());
        }
        let admitted: NonexecutingRuntimeProof =
            serde_json::from_value(request.provider_plan.clone()).map_err(|_| invalid())?;
        let fresh = self
            .hosted
            .inspect_nonexecuting_runtime(&request.source)
            .await?
            .ok_or_else(invalid)?;
        if !codex_recovery_nonexecuting_identity(
            CodexNonexecutingIdentity {
                version: admitted.version,
                runtime: admitted.handle.as_str(),
                request_digest: &admitted.request_sha256,
                home: &admitted.home_identity,
            },
            CodexNonexecutingIdentity {
                version: fresh.version,
                runtime: fresh.handle.as_str(),
                request_digest: &fresh.request_sha256,
                home: &fresh.home_identity,
            },
        ) {
            return Err(invalid());
        }
        Ok(fresh)
    }

    async fn verify_recovery_identity(
        &self,
        request: &RuntimeRecoveryInspectionRequest,
    ) -> Result<()> {
        let mut observation = Observation::new(Stage::History);
        let status = observation.adapter(
            self.runtime_status(&request.runtime).await,
            Reason::NativeChanged,
        )?;
        observation.adapter(
            status.validate_for(&request.identity).map_err(Into::into),
            Reason::NativeChanged,
        )?;
        let reason = match codex_recovery_boot_status(
            &request.boot_id,
            &status.boot_id,
            status.restore_pending,
        ) {
            CodexRecoveryBootStatus::Ready => return Ok(()),
            CodexRecoveryBootStatus::ChangedBoot => Reason::BootMismatch,
            CodexRecoveryBootStatus::RestorePending => Reason::RestorePending,
        };
        observation.finish(reason);
        Err(invalid())
    }

    async fn provider_recovery_command(
        &self,
        request: &RuntimeRecoveryInspectionRequest,
        input: &Value,
    ) -> std::result::Result<Value, RuntimeRecoveryInspectionError> {
        let action = input["action"].as_str();
        let command = RuntimeRecoveryCommand {
            program: "/usr/bin/python3".into(),
            args: vec!["-I".into(), "-c".into(), RECOVERY_SCRIPT.into()],
            input: checked_command_input(input).map_err(AdapterError::from)?,
        };
        let mut observation = Observation::new(Stage::History);
        let output = observation.adapter(
            self.hosted
                .run_recovery_command(&request.runtime, &command)
                .await,
            Reason::NativeChanged,
        )?;
        let response: Value = serde_json::from_slice(&output).map_err(|_| {
            observation.finish(Reason::CorruptHistory);
            invalid()
        })?;
        let code = response["code"].as_str();
        match codex_recovery_reply(
            response["version"].as_i64(),
            response["status"].as_str(),
            code,
            action,
        ) {
            CodexRecoveryReply::Pass => Ok(response),
            CodexRecoveryReply::Malformed => {
                observation.finish(Reason::CorruptHistory);
                Err(invalid().into())
            }
            CodexRecoveryReply::Refused(reason) => {
                observation.finish(diagnostic_reason(reason));
                observation.provider_refusal(|| refusal_code::redact(code));
                Err(RuntimeRecoveryInspectionError::Refused)
            }
            CodexRecoveryReply::Retry(reason) => {
                observation.finish(diagnostic_reason(reason));
                observation.provider_refusal(|| refusal_code::redact(code));
                Err(AdapterError::Unavailable(
                    "original runtime recovery evidence is temporarily unavailable".into(),
                )
                .into())
            }
        }
    }
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("original runtime recovery evidence is incomplete or changed".into())
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;

fn diagnostic_reason(reason: CodexRecoveryReason) -> Reason {
    match reason {
        CodexRecoveryReason::Deadline => Reason::Deadline,
        CodexRecoveryReason::Unavailable => Reason::Unavailable,
        CodexRecoveryReason::MissingHistory => Reason::MissingHistory,
        CodexRecoveryReason::CorruptHistory => Reason::CorruptHistory,
        CodexRecoveryReason::BootMismatch => Reason::BootMismatch,
        CodexRecoveryReason::HomeChanged => Reason::HomeChanged,
        CodexRecoveryReason::LedgerFormatUnproved => Reason::LedgerFormatUnproved,
        CodexRecoveryReason::LedgerHeld => Reason::LedgerHeld,
        CodexRecoveryReason::NativeChanged => Reason::NativeChanged,
        CodexRecoveryReason::Ineligible => Reason::Ineligible,
    }
}

#[cfg(test)]
fn provider_refusal(code: &str) -> Reason {
    diagnostic_reason(codex_recovery_reason(code))
}
