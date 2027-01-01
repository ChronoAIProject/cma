//! Provider-neutral Sandbox lifecycle effects and their conservative defaults.

use std::collections::BTreeSet;

use cma_runtime_wire::{
    agent::{AgentOpenRequest, AgentSlot, PermissionLevel, SkillArchive},
    agent_attachment::{AgentAttachmentReceipt, AgentAttachmentRequest},
    agent_capacity_recovery::{CapacityRecoveryRequest, CapacityRecoveryResult},
    agent_filesystem::{
        AgentFileDeleteReceipt, AgentFileDeleteRequest, AgentFileListReceipt, AgentFileListRequest,
        AgentFileReadReceipt, AgentFileReadRequest, AgentFileRenameReceipt, AgentFileRenameRequest,
        AgentFileWriteReceipt, AgentFileWriteRequest,
    },
    capabilities::AdapterCapabilities,
    home_volume::{HomeVolumeAttachment, HomeVolumeRequest},
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxOwnerWatermark, SandboxTransportOwner,
    },
    prepared_agent_status::{PreparedAgentStatus, PreparedAgentStatusRequest},
    prompt_identity::PromptIdentity,
    runtime::RuntimeHandle,
    runtime_status::{ResourceReading, RuntimeStatus},
    wire::v4,
};
use tokio::sync::mpsc;

use crate::{
    conversation_channel::ConversationChannel,
    create_allocation::CreateAllocationRollback,
    desktop_ownership::{
        challenge, open, DesktopConnectionHandle, DesktopOwnedRuntime, DesktopOwnership,
        DesktopOwnershipChallenge,
    },
    error::{AdapterError, Result},
    inspection_admission::InspectionAdmission,
    provider_finality::{RuntimeFinalityReceipt, RuntimeProvisionReceipt},
    released_runtime::ReleasedRuntime,
    revive_receiver::PreparedReviveScope,
    runtime::{RetainedRuntimeAuthority, RuntimeTermination, RuntimeTransitionAction},
    runtime_recovery::RuntimeRecovery,
    runtime_retirement::RuntimeRetirement,
    runtime_startup_policy::RetainedStartupPolicyControl,
    ConversationUpdate,
};

mod contract;
pub mod default_rules;
mod refusals;
mod runtime_inspection;
mod runtime_provision;
mod validation;

use validation::{require_admitted_context, unsupported};

pub use contract::SandboxAdapter;

/// Provider-owned record and port types used by the single SandboxAdapter contract.
#[async_trait::async_trait]
pub trait SandboxAdapterTypes: Send + Sync + 'static {
    type ClaimRequest: Send + Sync;
    type HomeStore<'a>: ?Sized + Send + Sync + 'a;
    type NativePools<'a>: ?Sized + Send + Sync + 'a;
    type NativePoolBinding: Send;
    type AllocationClaim: Send + Sync;
    type AllocationRollbackJournal<'a>: ?Sized + Send + Sync + 'a;
    type AllocationFinality: Send;
    type Browser<'a>: ?Sized + Send + Sync + 'a;
    type StaleTurnProducer<'a>: ?Sized + Send + Sync + 'a;
    type CapacityRecoveryConnection: Send;

    /// Forward the census to the concrete native pool port, preserving its result.
    async fn native_sandbox_census<'p>(
        pools: &'p Self::NativePools<'p>,
        sandbox_ids: &BTreeSet<String>,
    ) -> Result<Vec<String>>;
}

/// Preserve the same Home claim specialization in every runtime request.
pub type SandboxSpec<F> =
    crate::runtime::SandboxSpec<HomeVolumeAttachment<<F as SandboxAdapterTypes>::ClaimRequest>>;
pub type RuntimeProvisionRequest<F> = crate::runtime::RuntimeProvisionRequest<
    HomeVolumeAttachment<<F as SandboxAdapterTypes>::ClaimRequest>,
    ReleasedRuntime,
>;
pub type RuntimeAdoptionRequest<F> = crate::runtime::RuntimeAdoptionRequest<
    RuntimeHandle,
    HomeVolumeAttachment<<F as SandboxAdapterTypes>::ClaimRequest>,
>;
pub type RuntimeObservation = crate::runtime::RuntimeObservation<RuntimeHandle>;
pub type RuntimeTransitionPermit = crate::runtime::RuntimeTransitionPermit<RuntimeHandle>;
pub type RuntimeInspection = crate::runtime::RuntimeInspection<RuntimeHandle, RuntimeStatus>;
