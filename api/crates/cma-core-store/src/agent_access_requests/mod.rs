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

pub mod collections;
pub mod owner_authority;
pub mod phase;
pub mod phase_encoding;
pub mod query_rules;
pub mod record_checks;
pub mod worker;
pub mod worker_rules;
pub use phase::AgentAccessPhase;
use phase::{
    decision_is_valid, delivered_generation, evidence_is_valid, notification_history_is_valid,
    record_lease_is_valid, DecisionKind, LeaseObservation, PhaseEvidence,
};

impl AgentAccessPhase {
    // formal: core — Forward the six public Sandbox statuses to the phase selector. | layer2_core | The Sandbox domain owns the result type and its wire names. | agent_access_requests::phase::AgentAccessPhase::select_status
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

    // formal: core — Preserve immutable and previously recorded progress. | legacy typed progress | Compare each retained value against its same field and pass the observations in field order. | agent_access_requests::record_checks::retains_progress
    pub fn extends(&self, previous: &Self) -> bool {
        record_checks::retains_progress(record_checks::ProgressMatches {
            renewed_from: self.renewed_from == previous.renewed_from,
            sandbox_operation_fence: self.sandbox_operation_fence
                == previous.sandbox_operation_fence,
            delivered_conversation_generation: self.delivered_conversation_generation
                == previous.delivered_conversation_generation,
            notification_intent: previous
                .notification_intent
                .as_ref()
                .map(|value| self.notification_intent.as_ref() == Some(value)),
            hot_update: previous
                .hot_update
                .as_ref()
                .map(|value| self.hot_update.as_ref() == Some(value)),
            pause_operation_id: previous
                .pause_operation_id
                .as_ref()
                .map(|value| self.pause_operation_id.as_ref() == Some(value)),
            grant_generation_floor: previous
                .grant_generation_floor
                .as_ref()
                .map(|value| self.grant_generation_floor.as_ref() == Some(value)),
            revive_operation_id: previous
                .revive_operation_id
                .as_ref()
                .map(|value| self.revive_operation_id.as_ref() == Some(value)),
            delivered_credential: previous
                .delivered_credential
                .as_ref()
                .map(|value| self.delivered_credential.as_ref() == Some(value)),
            delivered_runtime: previous
                .delivered_runtime
                .as_ref()
                .map(|value| self.delivered_runtime.as_ref() == Some(value)),
            notification_command_id: previous
                .notification_command_id
                .as_ref()
                .map(|value| self.notification_command_id.as_ref() == Some(value)),
        })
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
    // formal: core — Omit the stored scope mode only for Additive. | layer2_core ServiceId | Supply the payload of the replacement variant as a borrowed slice. | agent_access_requests::record_checks::is_additive_scope
    fn is_additive(&self) -> bool {
        let replacement = match self {
            Self::Additive => None,
            Self::Replace { expected_services } => Some(expected_services.as_slice()),
        };
        record_checks::is_additive_scope(replacement)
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

    // formal: core — Return the original approved scope or the existing conflict. | layer2_core ServiceId | Borrow the services only from a stored approval. | agent_access_requests::record_checks::require_approved
    pub fn approved_services(&self) -> Result<&[ServiceId], AgentAccessError> {
        let approved = match &self.decision {
            Some(AgentAccessDecision::Approved { services, .. }) => Some(services.as_slice()),
            _ => None,
        };
        record_checks::require_approved(approved, AgentAccessError::Conflict)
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

    // formal: blocked — Validate stored identity, phase evidence, progress and approval before persistence. | layer2_core, canonical digest | Project legacy identity and runtime evidence, check through the record and phase rules, and retain the order of the domain proposal and canonical digest calls. | agent_access_requests::access_request_document_refuses_inconsistent_phase_evidence
    fn validate(&self) -> Result<(), AgentAccessError> {
        self.proposal.validate()?;
        let identity = &self.requester;
        if !record_checks::record_revision_is_valid(self.revision)
            || !record_checks::stored_identity_is_valid(
                &self.id,
                &request_id(identity, &self.proposal.request_key)?,
                self.proposal.retry_of.as_deref(),
            )
            || !record_checks::header_evidence_is_valid(
                record_checks::HeaderIdentity {
                    body_digest: &self.body_sha256,
                    expected_digest: &digest(&self.proposal)?,
                    agent: identity.agent_id.as_str(),
                    creation_agent: identity.creation.agent_id.as_str(),
                    sandbox: identity.sandbox_id.as_str(),
                    creation_sandbox: identity.creation.sandbox_id.as_str(),
                },
                identity.conversation.as_bytes(),
                (&self.created_at, &self.updated_at),
            )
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
            || !record_checks::delivered_runtime_is_valid(
                self.progress.delivered_conversation_generation,
                self.progress.delivered_runtime.is_some(),
            )
            || self
                .progress
                .notification_intent
                .as_ref()
                .is_some_and(|intent| {
                    !record_checks::notification_is_valid_for_phase(
                        self.phase,
                        self.progress.hot_update.is_some(),
                    ) || !notification_history_is_valid(
                        intent.attempt,
                        intent.agent_revision,
                        intent.target_turn,
                        intent.previous_commands.len(),
                    ) || !collections::command_history_is_valid(
                        &intent
                            .previous_commands
                            .iter()
                            .map(AgentCommandId::as_str)
                            .collect::<Vec<_>>(),
                        self.progress
                            .notification_command_id
                            .as_ref()
                            .map(AgentCommandId::as_str),
                    )
                })
            || !record_checks::runtime_custody_is_valid(
                self.phase,
                self.progress.sandbox_operation_fence,
                self.progress.pause_operation_id.is_some(),
                self.progress.revive_operation_id.is_some(),
                self.progress.grant_generation_floor.is_some(),
                self.progress
                    .hot_update
                    .as_ref()
                    .map(|hot| record_checks::HotRuntimeEvidence {
                        next_authority: hot.lifecycle_next_authority,
                        provision_generation: hot.runtime.provision_generation,
                        delivered_runtime_matches_or_absent: self
                            .progress
                            .delivered_runtime
                            .as_ref()
                            .is_none_or(|runtime| runtime == &hot.runtime),
                    }),
            )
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
            if !record_checks::binding_matches(
                self.requester.sandbox_id.as_str(),
                self.expected_scope_revision,
                connection.is_some(),
                connection_binding
                    .as_ref()
                    .map(|binding| (binding.sandbox_id.as_str(), binding.scope_revision)),
            ) {
                return Err(AgentAccessError::Invalid);
            }
            let services = services.iter().map(ToString::to_string).collect::<Vec<_>>();
            layer2_core::sandbox::agent_access::validate_access_services(&services)?;
            if !collections::approval_key_hash_is_valid(command_key_hash.len())
                || !valid_owner_authorization(authorization)
                || !collections::approved_services_cover(
                    &self
                        .proposal
                        .services
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>(),
                    &services.iter().map(String::as_str).collect::<Vec<_>>(),
                )
                || !collections::approved_services_are_sorted(
                    &services
                        .iter()
                        .map(|service| service.as_bytes())
                        .collect::<Vec<_>>(),
                )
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
    if !record_checks::envelope_matches(value.get_str("_id").ok(), &record.id) {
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
// formal: core — Encode the exact live request lease. | BSON Document | Use the proved request keys, holder, token, schema and strict expiry. | agent_access_requests::query_rules::live_lease
pub fn lease_filter(lease: &AgentAccessLease, now: i64, schema_version: i64) -> Document {
    encode_live_lease(query_rules::live_lease(
        &lease.id,
        &lease.token,
        &lease.holder,
        now,
        schema_version,
    ))
}

// formal: no decision — Encode the proved live lease fields into BSON.
fn encode_live_lease(query: query_rules::LiveLease<'_>) -> Document {
    doc! {"_id": query.id, "document_schema_version": query.schema,
    "record.lease.id": query.lease_id, "record.lease.token": query.token,
    "record.lease.holder": query.holder, "record.lease.expires_at": {(query.comparison): query.after}}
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

// formal: core — Accept stored direct owner authority. | legacy authorization record | Borrow the original UTF-8 authority bytes and project the policy fields. | agent_access_requests::owner_authority::owner_authority_allows
pub fn valid_owner_authorization(value: &AgentAuthorizationRevision) -> bool {
    owner_authority::owner_authority_allows(
        value.policy_revision,
        value.grant_revision,
        value.replay_principal.is_some(),
        value.authority_id.as_bytes(),
    )
}

mod notification_payload;
