use std::path::Path;

use super::{corrupt, validate_terminal_shape, Operation, Record, Subject};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use cma_runtime::admission::mutation_header;
use cma_runtime::journal_operation::{journal_operation_subject, OperationEvidence};
use cma_runtime::journal_receipt::{journal_decoded_receipt, DecodedReceipt, ReceiptSubject};
use cma_runtime_wire::agent::AgentSlot;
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

// formal: core — Supply the decoded operation, native path components, and computed wire digest to the journal subject rule. | journal_operation::journal_operation_subject
pub(super) fn validate_operation(operation: &Operation, config: &RuntimeConfig) -> Result<()> {
    let id = operation.operation_id.as_str();
    let digest = operation.request_sha256.as_bytes();
    let payload = operation.payload_sha256.as_bytes();
    let invalid = || corrupt("runtime mutation operation identity is invalid");
    if !mutation_header(id.as_bytes(), digest, payload) {
        return Err(invalid());
    }

    let cwd_parts;
    let home_parts;
    let skill_digest;
    let evidence = match &operation.subject {
        Subject::AddWorktree {
            workspace,
            name,
            base,
        } => {
            let wire = cma_runtime_wire::workspace::WorktreeRequest {
                operation_id: operation.operation_id.clone(),
                request_sha256: operation.request_sha256.clone(),
                workspace: workspace.clone(),
                name: name.clone(),
                base: base.clone(),
            };
            OperationEvidence::AddWorktree {
                workspace,
                name,
                base,
                digest_valid: wire.has_valid_sha256(),
            }
        }
        Subject::RemoveWorktree { workspace, name } => {
            let wire = cma_runtime_wire::workspace::WorktreeRef {
                operation_id: operation.operation_id.clone(),
                request_sha256: operation.request_sha256.clone(),
                workspace: workspace.clone(),
                name: name.clone(),
            };
            OperationEvidence::RemoveWorktree {
                workspace,
                name,
                digest_valid: wire.has_valid_sha256(),
            }
        }
        Subject::InstallAgentSkill { request } => {
            skill_digest = request.computed_sha256();
            OperationEvidence::InstallSkill(crate::agent_skill_install::skill_evidence(
                request,
                &skill_digest,
            ))
        }
        Subject::CreateAgentHome { agent_id } => {
            OperationEvidence::CreateAgentHome { agent: agent_id }
        }
        Subject::OpenAgent {
            agent_id,
            cwd,
            home,
        } => {
            cwd_parts = journal_relative_parts(cwd, &config.home);
            home_parts = journal_relative_parts(home, &config.home);
            OperationEvidence::OpenAgent {
                agent: agent_id,
                cwd: cwd_parts.as_deref(),
                home: home_parts.as_deref(),
            }
        }
        Subject::CloseAgent { agent_id } => {
            let wire = cma_runtime_wire::agent::AgentCloseRequest {
                operation_id: operation.operation_id.clone(),
                request_sha256: operation.request_sha256.clone(),
                agent_id: AgentSlot::new(agent_id),
            };
            OperationEvidence::CloseAgent {
                agent: agent_id,
                digest_valid: wire.has_valid_sha256(),
            }
        }
        Subject::RemoveAgentHome { agent_id } => {
            let wire = cma_runtime_wire::agent::AgentHomeRemoveRequest {
                operation_id: operation.operation_id.clone(),
                request_sha256: operation.request_sha256.clone(),
                agent_id: AgentSlot::new(agent_id),
            };
            OperationEvidence::RemoveAgentHome {
                agent: agent_id,
                digest_valid: wire.has_valid_sha256(),
            }
        }
    };
    journal_operation_subject(id, digest, payload, evidence)
        .then_some(())
        .ok_or_else(invalid)
}

// formal: blocked — std::path::Path projects every component under the observed prefix for journal_receipt::journal_agent_path, journal_worktree_path and journal_operation::journal_worktree_cwd. | journal_receipt::journal_receipt_paths_use_original_custody
fn journal_relative_parts<'a>(
    path: &'a str,
    home: &Path,
) -> Option<Vec<cma_runtime::filesystem_rules::PathPart<'a>>> {
    Path::new(path)
        .strip_prefix(home)
        .ok()
        .map(crate::paths::path_parts)
}

// formal: core — Decode the subject-specific receipt and validate its fields against the retained operation. | journal_receipt::journal_decoded_receipt
fn valid_receipt(record: &Record, value: &serde_json::Value, config: &RuntimeConfig) -> bool {
    let operation = record.operation_id.as_bytes();
    let digest = record.request_sha256.as_bytes();
    match &record.subject {
        Subject::AddWorktree {
            workspace, name, ..
        } => serde_json::from_value::<cma_runtime_wire::workspace::WorktreeReceipt>(value.clone())
            .is_ok_and(|receipt| {
                let components = journal_relative_parts(&receipt.path, &config.home);
                journal_decoded_receipt(
                    operation,
                    digest,
                    ReceiptSubject::AddWorktree { workspace, name },
                    DecodedReceipt::WorktreeAdd {
                        identity: (
                            receipt.operation_id.as_bytes(),
                            receipt.request_sha256.as_bytes(),
                            receipt.workspace.as_bytes(),
                        ),
                        name: &receipt.name,
                        branch: &receipt.branch,
                        path: components.as_deref(),
                        commit: &receipt.base_commit,
                    },
                )
            }),
        Subject::RemoveWorktree { workspace, name } => serde_json::from_value::<
            cma_runtime_wire::workspace::WorktreeRemoveReceipt,
        >(value.clone())
        .is_ok_and(|receipt| {
            journal_decoded_receipt(
                operation,
                digest,
                ReceiptSubject::RemoveWorktree { workspace, name },
                DecodedReceipt::WorktreeRemove {
                    identity: (
                        receipt.operation_id.as_bytes(),
                        receipt.request_sha256.as_bytes(),
                        receipt.workspace.as_bytes(),
                    ),
                    name: &receipt.name,
                },
            )
        }),
        Subject::InstallAgentSkill { request } => serde_json::from_value::<
            cma_runtime_wire::agent_skill_install::AgentSkillInstallReceipt,
        >(value.clone())
        .is_ok_and(|receipt| {
            journal_decoded_receipt(
                operation,
                digest,
                ReceiptSubject::InstallSkill {
                    request: (
                        request.operation_id.as_bytes(),
                        request.request_sha256.as_bytes(),
                        request.agent_id.as_str().as_bytes(),
                    ),
                    skill: &request.skill.id,
                    archive: &request.skill.archive_sha256,
                },
                DecodedReceipt::Skill {
                    identity: (
                        receipt.operation_id.as_bytes(),
                        receipt.request_sha256.as_bytes(),
                        receipt.agent_id.as_str().as_bytes(),
                    ),
                    skill: &receipt.skill_id,
                    archive: &receipt.archive_sha256,
                },
            )
        }),
        Subject::CreateAgentHome { agent_id } => {
            serde_json::from_value::<HistoricalAgentHome>(value.clone()).is_ok_and(|receipt| {
                let components = journal_relative_parts(&receipt.path, &config.home);
                journal_decoded_receipt(
                    operation,
                    digest,
                    ReceiptSubject::CreateAgentHome { agent: agent_id },
                    DecodedReceipt::AgentHome {
                        identity: (
                            receipt.operation_id.as_bytes(),
                            receipt.request_sha256.as_bytes(),
                            receipt.agent_id.as_str().as_bytes(),
                        ),
                        path: components.as_deref(),
                    },
                )
            })
        }
        Subject::OpenAgent {
            agent_id,
            cwd,
            home,
        } => serde_json::from_value::<HistoricalAgentOpen>(value.clone()).is_ok_and(|receipt| {
            journal_decoded_receipt(
                operation,
                digest,
                ReceiptSubject::OpenAgent {
                    agent: agent_id,
                    cwd,
                    home,
                },
                DecodedReceipt::AgentOpen {
                    identity: (
                        receipt.operation_id.as_bytes(),
                        receipt.request_sha256.as_bytes(),
                        receipt.agent_id.as_str().as_bytes(),
                    ),
                    cwd: &receipt.cwd,
                    home: &receipt.home,
                    conversation: receipt.conversation_id.as_deref().map(str::as_bytes),
                },
            )
        }),
        Subject::CloseAgent { agent_id } => {
            serde_json::from_value::<HistoricalAgentRemoval>(value.clone()).is_ok_and(|receipt| {
                journal_decoded_receipt(
                    operation,
                    digest,
                    ReceiptSubject::CloseAgent { agent: agent_id },
                    DecodedReceipt::AgentRemoval {
                        identity: (
                            receipt.operation_id.as_bytes(),
                            receipt.request_sha256.as_bytes(),
                            receipt.agent_id.as_str().as_bytes(),
                        ),
                    },
                )
            })
        }
        Subject::RemoveAgentHome { agent_id } => {
            serde_json::from_value::<HistoricalAgentRemoval>(value.clone()).is_ok_and(|receipt| {
                journal_decoded_receipt(
                    operation,
                    digest,
                    ReceiptSubject::RemoveAgentHome { agent: agent_id },
                    DecodedReceipt::AgentRemoval {
                        identity: (
                            receipt.operation_id.as_bytes(),
                            receipt.request_sha256.as_bytes(),
                            receipt.agent_id.as_str().as_bytes(),
                        ),
                    },
                )
            })
        }
    }
}
