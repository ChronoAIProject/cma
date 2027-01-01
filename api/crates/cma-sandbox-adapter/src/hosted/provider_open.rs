//! Admit the original mutation and decode the exact typed guarded receipt.
use super::exchange_policy::{mutation_origin, MutationOrigin};
use super::guarded_close_telemetry::{decode_guarded_mutation, GuardedMutationTrace};
use super::hosted_control_transport::{HostedMutation, HostedMutationReceipt};
use cma_runtime_wire::{
    runtime_ledger_maintenance::valid_sha256,
    wire::{
        v4::{
            self, ControlResponse, InitializeWorkspaceFailureEvidence, MutationProvenance,
            MutationRefusal,
        },
        FencedReceipt,
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenRequestRefusal {
    Provenance,
    OperationId,
}

// formal: blocked — Admit the original fenced mutation before any provider effect. | Wire fenced request projection | Apply mutation_origin before the original operation digest check and preserve the original provenance. | provider_open::actual_open_input_rejects_invalid_provenance_before_operation_id
pub fn validate_mutation_input(
    mutation: &HostedMutation,
) -> Result<(u64, &str, &MutationProvenance), OpenRequestRefusal> {
    let (fence, operation_id, provenance) = mutation.authority();
    let provenance = match mutation_origin(
        provenance.map(|original| (original.originating_fence, original)),
        fence,
    ) {
        MutationOrigin::Receiver(original) => original,
        MutationOrigin::Missing | MutationOrigin::Invalid => {
            return Err(OpenRequestRefusal::Provenance)
        }
    };
    if !valid_sha256(operation_id) {
        return Err(OpenRequestRefusal::OperationId);
    }
    Ok((fence, operation_id, provenance))
}

pub enum OpenReplyRefusal<E> {
    InvalidTaggedReply,
    WrongOperation,
    InvalidTaggedReceipt,
    InvalidGuarded,
    Unavailable(http::StatusCode),
    StaleFence(u64),
    WorkspaceDiscarded(Option<InitializeWorkspaceFailureEvidence>),
    Correlation(E),
}

// formal: blocked — Decode the tagged or guarded response for the original actual mutation. | Serde JSON, Wire response variant and caller correlation | Apply the guarded status and fence rules before accepting the original route-specific receipt. | provider_open::actual_open_reply_preserves_guarded_receipt_and_refusals
pub fn decode_guarded_open_reply<E>(
    request: &HostedMutation,
    status: http::StatusCode,
    bytes: &[u8],
    sandbox_id: Option<&str>,
    runtime_pod_uid: Option<&str>,
    validate: impl FnOnce(&HostedMutationReceipt) -> Result<(), E>,
) -> Result<HostedMutationReceipt, OpenReplyRefusal<E>> {
    let (fence, operation_id, _) = request.authority();
    // Tagged companion replies contain the same fenced receipt in their data
    // field. Decode the tag strictly before using the shared guarded decoder.
    macro_rules! guarded {
        ($name:literal, $variant:ident, $payload:path, $bytes:expr) => {{
            let result = decode_guarded_mutation::<$payload, OpenReplyRefusal<E>>(
                GuardedMutationTrace {
                    operation: $name,
                    rt_op_id: operation_id,
                    request_fence: fence,
                    sandbox_id,
                    runtime_pod_uid,
                },
                status,
                $bytes,
                |receipt| {
                    validate(&HostedMutationReceipt::$variant(FencedReceipt::new(
                        fence,
                        receipt.clone(),
                    )))
                    .map_err(OpenReplyRefusal::Correlation)
                },
                || OpenReplyRefusal::InvalidGuarded,
                OpenReplyRefusal::Unavailable,
            )?;
            match result {
                Ok(receipt) => Ok(HostedMutationReceipt::$variant(receipt)),
                Err(MutationRefusal::StaleFence { current_fence }) => {
                    Err(OpenReplyRefusal::StaleFence(current_fence))
                }
            }
        }};
    }

    macro_rules! companion {
        ($name:literal, $tag:ident, $variant:ident, $payload:path) => {{
            let data = if status.is_success() {
                let parsed: ControlResponse = serde_json::from_slice(bytes)
                    .map_err(|_| OpenReplyRefusal::InvalidTaggedReply)?;
                let ControlResponse::$tag(receipt) = parsed else {
                    return Err(OpenReplyRefusal::WrongOperation);
                };
                serde_json::to_vec(&receipt).map_err(|_| OpenReplyRefusal::InvalidTaggedReceipt)?
            } else {
                Vec::new()
            };
            let inner = if status.is_success() {
                data.as_slice()
            } else {
                bytes
            };
            guarded!($name, $variant, $payload, inner)
        }};
    }

    match request {
        HostedMutation::Bootstrap(_) => {
            guarded!("bootstrap", Bootstrap, v4::BootstrapRuntimeReceipt, bytes)
        }
        HostedMutation::BootstrapPrepared(_) => guarded!(
            "bootstrap_prepared_runtime",
            BootstrapPrepared,
            v4::BootstrapPreparedRuntimeReceipt,
            bytes
        ),
        HostedMutation::InitializeWorkspace(initialize) => {
            if status == v4::INITIALIZE_WORKSPACE_DISCARDED_STATUS {
                return Err(OpenReplyRefusal::WorkspaceDiscarded(
                    super::provider_http::decode_workspace_discard(initialize, bytes),
                ));
            }
            guarded!(
                "initialize_workspace",
                InitializeWorkspace,
                v4::InitializeWorkspaceReceipt,
                bytes
            )
        }
        HostedMutation::RemoveWorkspace(_) => guarded!(
            "remove_workspace",
            RemoveWorkspace,
            v4::RemoveWorkspaceReceipt,
            bytes
        ),
        HostedMutation::OpenComplete(_) => guarded!(
            "open_agent_complete",
            OpenComplete,
            v4::OpenAgentCompleteReceipt,
            bytes
        ),
        HostedMutation::PurgeSlot(_) => guarded!(
            "purge_agent_slot",
            PurgeSlot,
            v4::PurgeAgentSlotReceipt,
            bytes
        ),
        HostedMutation::RestoreAndReopen(_) => guarded!(
            "restore_and_reopen_batch",
            RestoreAndReopen,
            v4::RestoreAndReopenBatchReceipt,
            bytes
        ),
        HostedMutation::PrepareResources(_) => companion!(
            "prepare_agent_resources",
            PrepareAgentResources,
            PrepareResources,
            v4::PrepareAgentResourcesReceipt
        ),
        HostedMutation::Restart(_) => companion!(
            "restart_agent",
            RestartAgent,
            Restart,
            v4::RestartAgentReceipt
        ),
        HostedMutation::Stop(_) => companion!("stop_agent", StopAgent, Stop, v4::StopAgentReceipt),
        HostedMutation::InstallSkill(_) => companion!(
            "install_skill",
            InstallSkill,
            InstallSkill,
            v4::InstallSkillReceipt
        ),
        HostedMutation::RotateCredential(_) => companion!(
            "rotate_credential",
            RotateCredential,
            RotateCredential,
            v4::RotateCredentialReceipt
        ),
    }
}
