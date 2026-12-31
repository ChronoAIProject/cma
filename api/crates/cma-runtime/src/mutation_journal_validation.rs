use std::path::Path;

use super::{corrupt, validate_terminal_shape, Operation, Record, Subject};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use cma_runtime::admission::{
    mutation_binding, receipt_binding, worktree_binding, AgentEvidence, ReceiptEvidence,
};
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::agent_process_identity::AgentProcessAction;
use serde::{Deserialize, Serialize};

// The on-disk journal predates contract 4 and keeps its exact receipt encoding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HistoricalAgentHome {
    pub(crate) operation_id: String,
    pub(crate) request_sha256: String,
    pub(crate) agent_id: AgentSlot,
    pub(crate) path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HistoricalAgentOpen {
    pub(crate) operation_id: String,
    pub(crate) request_sha256: String,
    pub(crate) agent_id: AgentSlot,
    pub(crate) cwd: String,
    pub(crate) home: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) conversation_id: Option<String>,
}

// Historical Stop and home-removal receipts have the same field set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HistoricalAgentRemoval {
    pub(crate) operation_id: String,
    pub(crate) request_sha256: String,
    pub(crate) agent_id: AgentSlot,
}

pub(super) fn validate_record(record: &Record, config: &RuntimeConfig) -> Result<()> {
    use cma_runtime::admission::{journal_binding, JournalMismatch};
    let actual = crate::mutation_scope::generation(config, &record.subject);
    match journal_binding(
        record.version,
        super::JOURNAL_VERSION,
        record.runtime_generation,
        actual,
    ) {
        Some(JournalMismatch::Version) => {
            return Err(corrupt("runtime mutation journal version is unsupported"))
        }
        Some(JournalMismatch::Generation) => {
            return Err(corrupt(
                "runtime mutation journal belongs to another process generation",
            ))
        }
        None => {}
    }
    validate_operation(&record.operation(), config)
        .map_err(|_| corrupt("runtime mutation operation identity is invalid"))?;
    if record
        .receipt
        .as_ref()
        .is_some_and(|receipt| !valid_receipt(record, receipt, config))
    {
        return Err(corrupt("runtime mutation receipt is invalid"));
    }
    validate_terminal_shape(record)
}

// formal: blocked — Borrow Serde subjects and observe Path, wire digest and process incarnation. | worktree_binding_contract, mutation_binding_contract
pub(super) fn validate_operation(operation: &Operation, config: &RuntimeConfig) -> Result<()> {
    let id = operation.operation_id.as_bytes();
    let request_digest = operation.request_sha256.as_bytes();
    let payload = operation.payload_sha256.as_bytes();
    let agent = |evidence| mutation_binding(id, request_digest, payload, evidence);
    let safe_agent = |id: &str| crate::paths::safe_component(id, "agent id").is_ok();
    let valid = cma_runtime::admission::mutation_header(id, request_digest, payload)
        && match &operation.subject {
            Subject::AddWorktree {
                workspace,
                name,
                base,
            } => {
                let expected = format!("worktree:{workspace}:{name}:add:v1");
                let wire = cma_runtime_wire::workspace::WorktreeRequest {
                    operation_id: operation.operation_id.clone(),
                    request_sha256: operation.request_sha256.clone(),
                    workspace: workspace.clone(),
                    name: name.clone(),
                    base: base.clone(),
                };
                worktree_binding(
                    id,
                    expected.as_bytes(),
                    request_digest,
                    payload,
                    (
                        crate::paths::safe_component(workspace, "workspace name").is_ok(),
                        crate::paths::safe_component(name, "worktree name").is_ok(),
                    ),
                    Some(crate::paths::validate_selector(base, "worktree base").is_ok()),
                    wire.has_valid_sha256(),
                )
            }
            Subject::RemoveWorktree { workspace, name } => {
                let expected = format!("worktree:{workspace}:{name}:remove:v1");
                let wire = cma_runtime_wire::workspace::WorktreeRef {
                    operation_id: operation.operation_id.clone(),
                    request_sha256: operation.request_sha256.clone(),
                    workspace: workspace.clone(),
                    name: name.clone(),
                };
                worktree_binding(
                    id,
                    expected.as_bytes(),
                    request_digest,
                    payload,
                    (
                        crate::paths::safe_component(workspace, "workspace name").is_ok(),
                        crate::paths::safe_component(name, "worktree name").is_ok(),
                    ),
                    None,
                    wire.has_valid_sha256(),
                )
            }
            Subject::InstallAgentSkill { request } => agent(AgentEvidence::Skill(
                request.operation_id.as_bytes(),
                request.request_sha256.as_bytes(),
                crate::agent_skill_install::validate(request).is_ok(),
            )),
            Subject::CreateAgentHome { agent_id } => agent(AgentEvidence::Create(
                safe_agent(agent_id),
                format!("agent:{agent_id}:home:create:v1").as_bytes(),
            )),
            Subject::OpenAgent {
                agent_id,
                cwd,
                home,
            } => agent(AgentEvidence::Open(
                safe_agent(agent_id),
                AgentProcessAction::Open
                    .incarnation(agent_id, &operation.operation_id)
                    .is_some(),
                Path::new(home) == config.agent_home(agent_id),
                crate::worktree::parse_path(&config.home, Path::new(cwd)).is_some(),
            )),
            Subject::CloseAgent { agent_id } => agent(AgentEvidence::Close(
                safe_agent(agent_id),
                AgentProcessAction::Close
                    .incarnation(agent_id, &operation.operation_id)
                    .is_some(),
                cma_runtime_wire::agent::AgentCloseRequest {
                    operation_id: operation.operation_id.clone(),
                    request_sha256: operation.request_sha256.clone(),
                    agent_id: AgentSlot::new(agent_id),
                }
                .has_valid_sha256(),
            )),
            Subject::RemoveAgentHome { agent_id } => agent(AgentEvidence::Remove(
                safe_agent(agent_id),
                format!("agent:{agent_id}:home:remove:v1").as_bytes(),
                cma_runtime_wire::agent::AgentHomeRemoveRequest {
                    operation_id: operation.operation_id.clone(),
                    request_sha256: operation.request_sha256.clone(),
                    agent_id: AgentSlot::new(agent_id),
                }
                .has_valid_sha256(),
            )),
        };
    valid
        .then_some(())
        .ok_or_else(|| corrupt("runtime mutation operation identity is invalid"))
}

// formal: blocked — Decode Serde receipts and compare native Path values before projecting fields. | receipt_binding_contract
fn valid_receipt(record: &Record, value: &serde_json::Value, config: &RuntimeConfig) -> bool {
    match &record.subject {
        Subject::AddWorktree {
            workspace, name, ..
        } => serde_json::from_value::<cma_runtime_wire::workspace::WorktreeReceipt>(value.clone())
            .is_ok_and(|receipt| {
                receipt_binding(
                    (
                        receipt.operation_id.as_bytes(),
                        receipt.request_sha256.as_bytes(),
                        receipt.workspace.as_bytes(),
                    ),
                    (
                        record.operation_id.as_bytes(),
                        record.request_sha256.as_bytes(),
                        workspace.as_bytes(),
                    ),
                    ReceiptEvidence::WorktreeAdd {
                        name: (receipt.name.as_bytes(), name.as_bytes()),
                        branch: (receipt.branch.as_bytes(), format!("cma/{name}").as_bytes()),
                        path_matches: Path::new(&receipt.path)
                            == crate::worktree::expected_path(&config.home, workspace, name),
                        base: receipt.base_commit.as_bytes(),
                    },
                )
            }),
        Subject::RemoveWorktree { workspace, name } => serde_json::from_value::<
            cma_runtime_wire::workspace::WorktreeRemoveReceipt,
        >(value.clone())
        .is_ok_and(|receipt| {
            receipt_binding(
                (
                    receipt.operation_id.as_bytes(),
                    receipt.request_sha256.as_bytes(),
                    receipt.workspace.as_bytes(),
                ),
                (
                    record.operation_id.as_bytes(),
                    record.request_sha256.as_bytes(),
                    workspace.as_bytes(),
                ),
                ReceiptEvidence::WorktreeRemove(receipt.name.as_bytes(), name.as_bytes()),
            )
        }),
        Subject::InstallAgentSkill { request } => serde_json::from_value::<
            cma_runtime_wire::agent_skill_install::AgentSkillInstallReceipt,
        >(value.clone())
        .is_ok_and(|receipt| {
            receipt_binding(
                (
                    receipt.operation_id.as_bytes(),
                    receipt.request_sha256.as_bytes(),
                    receipt.agent_id.as_str().as_bytes(),
                ),
                (
                    request.operation_id.as_bytes(),
                    request.request_sha256.as_bytes(),
                    request.agent_id.as_str().as_bytes(),
                ),
                ReceiptEvidence::Skill {
                    skill: (receipt.skill_id.as_bytes(), request.skill.id.as_bytes()),
                    archive: (
                        receipt.archive_sha256.as_bytes(),
                        request.skill.archive_sha256.as_bytes(),
                    ),
                },
            )
        }),
        Subject::CreateAgentHome { agent_id } => {
            serde_json::from_value::<HistoricalAgentHome>(value.clone()).is_ok_and(|receipt| {
                receipt_binding(
                    (
                        receipt.operation_id.as_bytes(),
                        receipt.request_sha256.as_bytes(),
                        receipt.agent_id.as_str().as_bytes(),
                    ),
                    (
                        record.operation_id.as_bytes(),
                        record.request_sha256.as_bytes(),
                        agent_id.as_bytes(),
                    ),
                    ReceiptEvidence::AgentHome(
                        Path::new(&receipt.path) == config.agent_home(agent_id),
                    ),
                )
            })
        }
        Subject::OpenAgent {
            agent_id,
            cwd,
            home,
        } => serde_json::from_value::<HistoricalAgentOpen>(value.clone()).is_ok_and(|receipt| {
            receipt_binding(
                (
                    receipt.operation_id.as_bytes(),
                    receipt.request_sha256.as_bytes(),
                    receipt.agent_id.as_str().as_bytes(),
                ),
                (
                    record.operation_id.as_bytes(),
                    record.request_sha256.as_bytes(),
                    agent_id.as_bytes(),
                ),
                ReceiptEvidence::AgentOpen {
                    cwd: (receipt.cwd.as_bytes(), cwd.as_bytes()),
                    home: (receipt.home.as_bytes(), home.as_bytes()),
                    conversation: receipt.conversation_id.as_deref().map(str::as_bytes),
                },
            )
        }),
        Subject::CloseAgent { agent_id } | Subject::RemoveAgentHome { agent_id } => {
            serde_json::from_value::<HistoricalAgentRemoval>(value.clone()).is_ok_and(|receipt| {
                receipt_binding(
                    (
                        receipt.operation_id.as_bytes(),
                        receipt.request_sha256.as_bytes(),
                        receipt.agent_id.as_str().as_bytes(),
                    ),
                    (
                        record.operation_id.as_bytes(),
                        record.request_sha256.as_bytes(),
                        agent_id.as_bytes(),
                    ),
                    ReceiptEvidence::TargetOnly,
                )
            })
        }
    }
}
