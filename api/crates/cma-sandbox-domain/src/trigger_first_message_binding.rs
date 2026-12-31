use cma_conversation_types::sandbox::agent_io::AdmissionReceipt;
use cma_types::{AgentId, LaunchId, SandboxId, WorkspaceId, WorktreeId};
use serde::{Deserialize, Serialize};

use crate::first_message::FirstMessagePurpose;
use crate::retained_launch_protocol::LaunchInputProtocol;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("trigger_first_message_binding_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
pub struct TriggerFirstMessageOnboarding {
    pub operation_id: String,
    pub purpose: FirstMessagePurpose,
    pub desktop: bool,
}

impl PartialEq for TriggerFirstMessageOnboarding {
    // formal: core — Compare the original operation, purpose and desktop flag. | trigger_first_message_binding::same_first_message_onboarding
    fn eq(&self, other: &Self) -> bool {
        same_first_message_onboarding(self, other)
    }
}

// Rule — Exact retained onboarding includes the original operation, purpose and desktop flag.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures first_message_onboarding_equality_rule(left, right, equal)))]
pub fn same_first_message_onboarding(
    left: &TriggerFirstMessageOnboarding,
    right: &TriggerFirstMessageOnboarding,
) -> bool {
    left.operation_id.as_str() == right.operation_id.as_str()
        && left.purpose as u8 == right.purpose as u8
        && left.desktop == right.desktop
}

// Rule — Only a retained onboarding record with Setup purpose takes the setup route.
#[cfg_attr(verus_keep_ghost, verus_spec(setup => ensures first_message_onboarding_setup_rule(onboarding, setup)))]
pub fn first_message_onboarding_is_setup(onboarding: Option<FirstMessagePurpose>) -> bool {
    matches!(onboarding, Some(FirstMessagePurpose::Setup))
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "TriggerFirstMessageOnboarding", rename = "Onboarding", deny_unknown_fields)]
struct TriggerFirstMessageOnboardingWire {
    operation_id: String,
    purpose: FirstMessagePurpose,
    desktop: bool,
}

impl Serialize for TriggerFirstMessageOnboarding {
    // formal: no decision — Encode the retained Onboarding fields through Serde.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        TriggerFirstMessageOnboardingWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for TriggerFirstMessageOnboarding {
    // formal: no decision — Decode the retained Onboarding fields through Serde.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        TriggerFirstMessageOnboardingWire::deserialize(deserializer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "TriggerFirstMessageBinding", deny_unknown_fields)]
pub struct TriggerFirstMessageBindingFields {
    pub schema_version: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_id: Option<LaunchId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<LaunchInputProtocol>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_trigger_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub onboarding: Option<TriggerFirstMessageOnboarding>,
    pub creation_key: String,
    pub creation_fingerprint: String,
    pub agent_created_at: String,
    pub sandbox_created_at: String,
    pub profile_digest: String,
    pub workspace_id: WorkspaceId,
    pub worktree_id: WorktreeId,
    pub sandbox_id: SandboxId,
    pub origin_key: String,
    pub payload_sha256: String,
    pub queued_at: String,
    pub receipt: AdmissionReceipt,
    pub key_sha256: String,
    pub queue_deadline: String,
}

/// Permanent execution identity the store verifies against the accepted command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TriggerFirstMessageBinding(TriggerFirstMessageBindingFields);

impl TriggerFirstMessageBinding {
    // formal: no decision — Retain the binding fields supplied by the caller.
    pub fn from_retained_fields(fields: TriggerFirstMessageBindingFields) -> Self {
        Self(fields)
    }

    // formal: no decision — Borrow the retained evidence fields unchanged.
    pub fn retained_fields(&self) -> &TriggerFirstMessageBindingFields {
        &self.0
    }

    // formal: no decision — Assign the already admitted trigger and launch identity.
    pub fn set_trigger_identity(&mut self, launch_id: LaunchId, trigger_id: String) {
        self.0.launch_id = Some(launch_id);
        self.0.legacy_trigger_id = Some(trigger_id);
    }

    // formal: no decision — Retain the validated protocol and clear the legacy discriminator.
    pub fn set_launch_protocol(&mut self, protocol: LaunchInputProtocol) {
        self.0.protocol = Some(protocol);
        self.0.legacy_trigger_id = None;
    }

    // formal: no decision — Retain the supplied onboarding identity and options.
    pub fn set_onboarding(&mut self, onboarding: TriggerFirstMessageOnboarding) {
        self.0.onboarding = Some(onboarding);
    }

    // formal: no decision — Assign the receipt already checked by the ledger caller.
    pub fn replace_receipt(&mut self, receipt: AdmissionReceipt) {
        self.0.receipt = receipt;
    }

    // formal: no decision — Borrow the persisted launch ID.
    pub fn launch_id(&self) -> Option<&LaunchId> {
        self.0.launch_id.as_ref()
    }

    // formal: no decision — Observe the stored optional onboarding source.
    pub fn is_onboarding(&self) -> bool {
        self.0.onboarding.is_some()
    }

    // formal: core — Select the route from the actual borrowed onboarding purpose. | trigger_first_message_binding::first_message_onboarding_is_setup
    pub fn is_onboarding_setup(&self) -> bool {
        first_message_onboarding_is_setup(self.0.onboarding.as_ref().map(|source| source.purpose))
    }

    // formal: open — Prove the launch and onboarding document-key namespaces before rendering.
    pub fn document_key(&self) -> String {
        self.0.launch_id.as_ref().map_or_else(
            || format!("onboarding:{}", self.agent_id()),
            ToString::to_string,
        )
    }

    // formal: no decision — Borrow the Agent ID recorded on the command envelope.
    pub fn agent_id(&self) -> &AgentId {
        &self.0.receipt.envelope.agent_id
    }

    // formal: no decision — Borrow the exact persisted admission receipt.
    pub fn receipt(&self) -> &AdmissionReceipt {
        &self.0.receipt
    }

    // formal: no decision — Borrow the Sandbox ID in the retained binding.
    pub fn sandbox_id(&self) -> &SandboxId {
        &self.0.sandbox_id
    }
}
