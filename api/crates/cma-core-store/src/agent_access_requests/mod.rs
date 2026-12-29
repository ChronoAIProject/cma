//! Stored Agent access request records and their MongoDB document envelope.

use cma_kit_mongo::record_bson;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_access::{AgentAccessError, AgentAccessRequest, AgentAccessStatus};
use layer2_core::sandbox::agent_access_tool::{AgentAccessProposal, AgentAccessRequester};
use layer2_core::sandbox::agent_io::AgentAuthorizationRevision;
use layer2_core::sandbox::{
    RuntimeBinding, SandboxCredentialAuthority, ServiceConnectionSelection,
};
use layer2_core::{SandboxId, ServiceId};
use mongodb::bson::{doc, Document};
use serde::{Deserialize, Serialize};

pub mod phase;
mod phase_encoding;
pub use phase::AgentAccessPhase;
use phase::{
    decision_is_valid, delivered_generation, evidence_is_valid, notification_history_is_valid,
    record_lease_is_valid, DecisionKind, LeaseObservation, PhaseEvidence,
};

impl AgentAccessPhase {
    // formal: blocked — Forward the six public Sandbox statuses to the phase selector. | layer2_core | The Sandbox domain owns the result type and its wire names. | agent_access_requests::access_request_phases_keep_their_stored_tags_and_public_status
    pub fn status(self) -> AgentAccessStatus {
        use AgentAccessStatus::*;
        self.select_status([Pending, Connecting, Applying, Succeeded, Denied, Failed])
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentAccessDecision {
    Approved {
        command_key_hash: String,
        services: Vec<ServiceId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection: Option<ServiceConnectionSelection>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection_binding: Option<ConnectionApprovalBinding>,
        authorization: AgentAuthorizationRevision,
    },
    Denied {
        command_key_hash: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionApprovalBinding {
    pub sandbox_id: SandboxId,
    pub scope_revision: u64,
    pub credential_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAccessLease {
    pub id: String,
    pub token: String,
    pub holder: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAccessHotUpdate {
    pub runtime: RuntimeBinding,
    pub lifecycle_next_authority: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAccessNotificationIntent {
    pub attempt: u32,
    pub agent_revision: u64,
    pub target_turn: Option<u64>,
    pub previous_commands: Vec<AgentCommandId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAccessProgress {
    /// Fresh owner consent for this exact scope; the earlier audit stays intact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewed_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification_intent: Option<AgentAccessNotificationIntent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hot_update: Option<AgentAccessHotUpdate>,
    /// Fence observed at hot grant admission or proved at Revive completion.
    /// Zero records a Sandbox with no retained operation. Older grants omit the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_operation_fence: Option<u64>,
    pub pause_operation_id: Option<String>,
    pub grant_generation_floor: Option<u64>,
    pub revive_operation_id: Option<String>,
    pub delivered_credential: Option<SandboxCredentialAuthority>,
    pub delivered_runtime: Option<RuntimeBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_conversation_generation: Option<u64>,
    pub notification_command_id: Option<AgentCommandId>,
}
impl AgentAccessProgress {
    // formal: core — Prefer the explicit conversation generation and retain the historical runtime fallback. | layer2_core RuntimeBinding | Read the legacy provision generation from the stored delivered runtime. | agent_access_requests::phase::delivered_generation
    pub fn delivered_conversation_generation(&self) -> Option<u64> {
        let legacy = self
            .delivered_runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation);
        delivered_generation(self.delivered_conversation_generation, legacy)
    }

    // formal: blocked — Keep established progress and require the immutable fields to match exactly. | layer2_core runtime, credential and command values | Whole-value equality uses legacy opaque types. | agent_access_requests::access_request_progress_keeps_legacy_generation_and_existing_evidence
    pub fn extends(&self, previous: &Self) -> bool {
        self.renewed_from == previous.renewed_from
            && (previous.notification_intent.is_none()
                || self.notification_intent == previous.notification_intent)
            && (previous.hot_update.is_none() || self.hot_update == previous.hot_update)
            && self.sandbox_operation_fence == previous.sandbox_operation_fence
            && (previous.pause_operation_id.is_none()
                || self.pause_operation_id == previous.pause_operation_id)
            && (previous.grant_generation_floor.is_none()
                || self.grant_generation_floor == previous.grant_generation_floor)
            && (previous.revive_operation_id.is_none()
                || self.revive_operation_id == previous.revive_operation_id)
            && (previous.delivered_credential.is_none()
                || self.delivered_credential == previous.delivered_credential)
            && (previous.delivered_runtime.is_none()
                || self.delivered_runtime == previous.delivered_runtime)
            && self.delivered_conversation_generation == previous.delivered_conversation_generation
            && (previous.notification_command_id.is_none()
                || self.notification_command_id == previous.notification_command_id)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentAccessScopeMode {
    #[default]
    Additive,
    Replace {
        expected_services: Vec<ServiceId>,
    },
}
impl AgentAccessScopeMode {
    // formal: blocked — Omit the stored scope mode only for Additive. | layer2_core ServiceId | The legacy vector element in the other variant has no verified import. | agent_access_requests::access_request_record_preserves_the_exact_previous_document_and_view
    fn is_additive(&self) -> bool {
        matches!(self, Self::Additive)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAccessRecord {
    #[serde(default, skip_serializing_if = "AgentAccessScopeMode::is_additive")]
    pub scope_mode: AgentAccessScopeMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_scope_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_bindings: Option<Vec<layer2_core::sandbox::agent_access_catalog::CatalogBinding>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_sequence: Option<u64>,
    pub id: String,
    pub requester: AgentAccessRequester,
    pub proposal: AgentAccessProposal,
    pub body_sha256: String,
    pub phase: AgentAccessPhase,
    pub decision: Option<AgentAccessDecision>,
    pub lease: Option<AgentAccessLease>,
    pub progress: AgentAccessProgress,
    pub approved_at: Option<String>,
    pub retry_at: i64,
    pub created_at: String,
    pub updated_at: String,
    pub revision: u64,
    pub error: Option<String>,
}
impl AgentAccessRecord {
    // formal: blocked — Project the persisted request into its public Sandbox result. | layer2_core public request type | The result combines legacy typed identity and proposal fields. | agent_access_requests::access_request_record_preserves_the_exact_previous_document_and_view
    pub fn view(&self) -> AgentAccessRequest {
        AgentAccessRequest {
            id: self.id.clone(),
            agent_id: self.requester.agent_id.clone(),
            status: self.phase.status(),
            services: self.proposal.services.clone(),
            reason: self.proposal.reason.clone(),
            conversation_sequence: self.conversation_sequence,
            retry_of: self.proposal.retry_of.clone(),
            error: self.error.clone(),
            github_approval: None,
        }
    }

    // formal: blocked — Return the exact approved scope or the existing conflict. | layer2_core ServiceId | The returned slice contains legacy IDs. | agent_access_requests::access_request_document_refuses_inconsistent_phase_evidence
    pub fn approved_services(&self) -> Result<&[ServiceId], AgentAccessError> {
        match &self.decision {
            Some(AgentAccessDecision::Approved { services, .. }) => Ok(services),
            _ => Err(AgentAccessError::Conflict),
        }
    }

    // formal: blocked — Project the exact approved connection. | layer2_core ServiceConnectionSelection | The return type is a legacy domain value. | agent_access_requests::access_request_record_preserves_the_exact_previous_document_and_view
    pub fn approved_connection(&self) -> Option<&ServiceConnectionSelection> {
        match &self.decision {
            Some(AgentAccessDecision::Approved { connection, .. }) => connection.as_ref(),
            _ => None,
        }
    }

    // formal: blocked — Project the approved connection binding only. | layer2_core SandboxId | The stored binding nests a legacy identity. | agent_access_requests::access_request_record_preserves_the_exact_previous_document_and_view
    pub fn approved_connection_binding(&self) -> Option<&ConnectionApprovalBinding> {
        match &self.decision {
            Some(AgentAccessDecision::Approved {
                connection_binding, ..
            }) => connection_binding.as_ref(),
            _ => None,
        }
    }

    // formal: blocked — Validate stored identity, phase evidence, progress and approval before persistence. | layer2_core, canonical digest | The executable phase and evidence decisions have separate contracts. Cross-record and notification validation still use legacy types. | agent_access_requests::access_request_document_refuses_inconsistent_phase_evidence
    fn validate(&self) -> Result<(), AgentAccessError> {
        self.proposal.validate()?;
        let identity = &self.requester;
        if self.revision == 0
            || self.id != request_id(identity, &self.proposal.request_key)?
            || self.proposal.retry_of.as_deref() == Some(&self.id)
            || self.body_sha256 != digest(&self.proposal)?
            || identity.agent_id != identity.creation.agent_id
            || identity.sandbox_id != identity.creation.sandbox_id
            || identity.conversation.is_empty()
            || identity.conversation.len() > 512
            || identity.conversation.chars().any(char::is_control)
            || self.created_at.is_empty()
            || self.updated_at.is_empty()
            || !decision_is_valid(
                self.phase,
                match self.decision {
                    None => DecisionKind::None,
                    Some(AgentAccessDecision::Approved { .. }) => DecisionKind::Approved,
                    Some(AgentAccessDecision::Denied { .. }) => DecisionKind::Denied,
                },
                self.approved_at.is_some(),
            )
            || !record_lease_is_valid(
                &self.id,
                self.phase,
                self.lease.as_ref().map(|lease| LeaseObservation {
                    request_id: &lease.id,
                    token: &lease.token,
                    holder: &lease.holder,
                    expires_at: lease.expires_at,
                }),
            )
            || !evidence_is_valid(
                self.phase,
                PhaseEvidence {
                    hot_update: self.progress.hot_update.is_some(),
                    pause: self.progress.pause_operation_id.is_some(),
                    grant: self.progress.grant_generation_floor.is_some(),
                    revive: self.progress.revive_operation_id.is_some(),
                    credential: self.progress.delivered_credential.is_some(),
                    runtime: self.progress.delivered_runtime.is_some(),
                    notification: self.progress.notification_command_id.is_some(),
                },
            )
            || self
                .progress
                .delivered_conversation_generation
                .is_some_and(|generation| {
                    generation == 0 || self.progress.delivered_runtime.is_none()
                })
            || self
                .progress
                .notification_intent
                .as_ref()
                .is_some_and(|intent| {
                    self.progress.hot_update.is_none()
                        || !matches!(
                            self.phase,
                            AgentAccessPhase::Notifying
                                | AgentAccessPhase::Succeeded
                                | AgentAccessPhase::Failed
                        )
                        || !notification_history_is_valid(
                            intent.attempt,
                            intent.agent_revision,
                            intent.target_turn,
                            intent.previous_commands.len(),
                        )
                        || intent.previous_commands.iter().any(|id| {
                            id.as_str().is_empty()
                                || Some(id) == self.progress.notification_command_id.as_ref()
                        })
                        || intent
                            .previous_commands
                            .iter()
                            .collect::<std::collections::BTreeSet<_>>()
                            .len()
                            != intent.previous_commands.len()
                })
            || self.phase == AgentAccessPhase::Updating && self.progress.hot_update.is_none()
            || self.progress.sandbox_operation_fence.is_some_and(|fence| {
                self.progress.hot_update.is_none()
                    && (fence == 0 || self.progress.revive_operation_id.is_none())
            })
            || self.progress.hot_update.as_ref().is_some_and(|hot| {
                !matches!(
                    self.phase,
                    AgentAccessPhase::Updating
                        | AgentAccessPhase::Notifying
                        | AgentAccessPhase::Succeeded
                        | AgentAccessPhase::Failed
                ) || self.progress.pause_operation_id.is_some()
                    || self.progress.revive_operation_id.is_some()
                    || self.progress.grant_generation_floor.is_none()
                    || hot.lifecycle_next_authority == 0
                    || hot.runtime.provision_generation.is_none()
                    || self
                        .progress
                        .delivered_runtime
                        .as_ref()
                        .is_some_and(|runtime| runtime != &hot.runtime)
            })
        {
            return Err(AgentAccessError::Invalid);
        }
        if let Some(AgentAccessDecision::Approved {
            services,
            authorization,
            command_key_hash,
            connection,
            connection_binding,
        }) = &self.decision
        {
            if connection
                .as_ref()
                .is_some_and(|selection| !selection.matches_scope(services))
            {
                return Err(AgentAccessError::Invalid);
            }
            if connection_binding.as_ref().is_some_and(|binding| {
                connection.is_none()
                    || binding.sandbox_id != self.requester.sandbox_id
                    || Some(binding.scope_revision) != self.expected_scope_revision
            }) {
                return Err(AgentAccessError::Invalid);
            }
            let services = services.iter().map(ToString::to_string).collect::<Vec<_>>();
            layer2_core::sandbox::agent_access::validate_access_services(&services)?;
            if command_key_hash.len() != 64
                || !valid_owner_authorization(authorization)
                || !self
                    .proposal
                    .services
                    .iter()
                    .all(|value| services.contains(value))
                || services.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return Err(AgentAccessError::Invalid);
            }
        }
        Ok(())
    }
}

// formal: blocked — Read only a valid document with a matching envelope identity. | BSON and caller decoder | Decode, validation and envelope failures map to Unavailable. | agent_access_requests::access_request_record_preserves_the_exact_previous_document_and_view
pub fn read(
    value: &Document,
    decode: impl FnOnce(&Document) -> Result<AgentAccessRecord, String>,
) -> Result<AgentAccessRecord, AgentAccessError> {
    let record = decode(value).map_err(|_| AgentAccessError::Unavailable)?;
    record
        .validate()
        .map_err(|_| AgentAccessError::Unavailable)?;
    if value.get_str("_id").ok() != Some(&record.id) {
        return Err(AgentAccessError::Unavailable);
    }
    Ok(record)
}
// formal: blocked — Write the exact versioned record envelope after validation. | BSON and Serde | The driver owns serialization and its failure. | agent_access_requests::access_request_record_preserves_the_exact_previous_document_and_view
pub fn document(
    record: &AgentAccessRecord,
    schema_version: i64,
) -> Result<Document, AgentAccessError> {
    record.validate()?;
    Ok(
        doc! {"_id": &record.id, "document_schema_version": schema_version,
        "record": record_bson(record).map_err(|_| AgentAccessError::Unavailable)?},
    )
}
// formal: blocked — Bind the request, schema, lease token, worker and strict expiry. | BSON | The driver owns Document construction. | agent_access_requests::access_request_lease_filter_retains_the_exact_fence_and_cutoff
pub fn lease_filter(lease: &AgentAccessLease, now: i64, schema_version: i64) -> Document {
    doc! {"_id": &lease.id, "document_schema_version": schema_version,
    "record.lease.id": &lease.id, "record.lease.token": &lease.token,
    "record.lease.holder": &lease.holder, "record.lease.expires_at": {"$gt": now}}
}
// formal: blocked — Digest the versioned creation identity and exact request key. | canonical digest | The unchanged domain digest takes a legacy creation record. | agent_access_requests::access_request_record_preserves_the_exact_previous_document_and_view
pub fn request_id(identity: &AgentAccessRequester, key: &str) -> Result<String, AgentAccessError> {
    Ok(format!(
        "aar_{}",
        digest(&("agent-access-request-v1", &identity.creation, key))?
    ))
}
// formal: blocked — Use the domain canonical digest and map serialization failures to Unavailable. | layer2_core, serde | The domain digest and its input are opaque here. | agent_access_requests::access_request_record_preserves_the_exact_previous_document_and_view
pub fn digest(value: &impl Serialize) -> Result<String, AgentAccessError> {
    layer2_core::profiles::content_digest(value).map_err(|_| AgentAccessError::Unavailable)
}

// formal: blocked — Accept only personal or owner API authority with the required policy and no delegation. | layer2_core AgentAuthorizationRevision | The stored type and string parser lack verified imports. | agent_access_requests::access_request_owner_authority_keeps_the_retained_policy_and_token_grammar
pub fn valid_owner_authorization(value: &AgentAuthorizationRevision) -> bool {
    if value.policy_revision == 0
        || value.grant_revision.is_some()
        || value.replay_principal.is_some()
        || value.authority_id.chars().any(char::is_control)
    {
        return false;
    }
    if let Some(id) = value.authority_id.strip_prefix("personal:") {
        return !id.is_empty();
    }
    value
        .authority_id
        .strip_prefix("owner-api:")
        .and_then(|id| id.split_once(':'))
        .is_some_and(|(id, expiry)| {
            id.len() == 64
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
                && expiry.parse::<u64>().is_ok_and(|seconds| seconds > 0)
        })
}

mod notification_payload;
