//! Decode the claimed Delete receipt from the same snapshot as its Agent.

use cma_core_store::delete_publication::{
    receipt_route::{
        check_claimed_delete_receipt, AgentRuntimeEffects, DeleteReceiptAction,
        DeleteReceiptCompletion, DeleteReceiptRead, DeleteReceiptStored, DeleteReceiptSubject,
    },
    terminal_receipt::{DeleteReceiptEvidence, DeleteReceiptIdentity, DeleteReceiptMarker},
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Agent, AgentOrigin};
use layer3_adapter::wire::v4::PurgeAgentSlotResponse;
use mongodb::bson::{deserialize_from_document, Document};

use super::super::undispatched::journal_observations;

// formal: blocked — Decode the receipt and project its exact stored evidence. | MongoDB BSON and effect-key derivation | check_claimed_delete_receipt determines the next read and compares the original journal or purge key. | sandbox::agent_worker_tests::cleanup_scheduling_tests::cleanup_continuation_recovers_lost_purge_reply_with_the_same_key
pub(in crate::store) fn claimed_delete_receipt_matches(row: &Document, agent: &Agent) -> bool {
    use DeleteReceiptAction::*;

    let subject = DeleteReceiptSubject {
        status: agent.status,
        deleted_at: agent
            .deleted_at
            .as_deref()
            .and_then(layer2_core::seconds_from_rfc3339),
        expected: DeleteReceiptIdentity {
            agent: agent.id.as_str(),
            owner: agent.owner.as_str(),
            sandbox: agent.sandbox_id.as_str(),
            workspace: agent.workspace_id.as_str(),
            worktree: agent.worktree_id.as_str(),
        },
        row: DeleteReceiptIdentity {
            agent: row.get_str("_id").ok(),
            owner: row.get_str("owner").ok(),
            sandbox: row.get_str("sandbox_id").ok(),
            workspace: row.get_str("workspace_id").ok(),
            worktree: row.get_str("worktree_id").ok(),
        },
    };
    if !matches!(
        check_claimed_delete_receipt(DeleteReceiptRead::Subject(subject)),
        ReadStored
    ) {
        return false;
    }
    let lease = row
        .get_document("op_lease")
        .ok()
        .and_then(|lease| deserialize_from_document::<ActiveOpLease>(lease.clone()).ok());
    let marker = row
        .get_document("agent_settled_operation")
        .ok()
        .map(|settled| DeleteReceiptMarker {
            row_revision: row.get_i64("revision").ok(),
            operation: settled.get_str("operation_id").ok(),
            write_fence: settled.get_i64("op_fence").ok(),
            settled_revision: settled.get_i64("observation_generation").ok(),
        });
    let proof = row.get_document("agent_delete_finality").ok();
    let observation = lease.as_ref().map(ActiveOpLease::observe);
    let stored = DeleteReceiptStored {
        lease: observation.as_ref(),
        marker,
        revision: agent.revision,
        kind: proof.map(|proof| proof.get_str("kind").ok()),
    };
    let route = check_claimed_delete_receipt(DeleteReceiptRead::Stored(stored));
    let (Some(lease), Some(proof)) = (lease.as_ref(), proof) else {
        return false;
    };
    let purge;
    let evidence = match route {
        ReadUndispatched => Some(DeleteReceiptEvidence::Undispatched {
            fields: proof.len(),
        }),
        ReadOffline => Some(DeleteReceiptEvidence::Offline {
            fields: proof.len(),
            sandbox_fence: proof.get_i64("sandbox_fence").ok(),
        }),
        DecodePurge => {
            purge = deserialize_from_document::<PurgeAgentSlotResponse>(proof.clone()).ok();
            purge.as_ref().map(|reply| DeleteReceiptEvidence::Purged {
                fence: reply.authority_fence,
                slot: reply.receipt.slot.as_str(),
                operation: &reply.receipt.rt_op_id,
            })
        }
        _ => return false,
    };
    let journal;
    let expected;
    let completion = match check_claimed_delete_receipt(DeleteReceiptRead::Finality {
        evidence,
        agent: agent.id.as_str(),
        fence: lease.op_fence,
    }) {
        CheckOffline => DeleteReceiptCompletion::Offline,
        ReadJournal => {
            journal = journal_observations(row, agent);
            DeleteReceiptCompletion::Journal {
                lifecycle_origin: matches!(agent.origin, AgentOrigin::Lifecycle { .. }),
                runtime: AgentRuntimeEffects {
                    work_receipts: !agent.work.receipts.is_empty(),
                    cleanup_debt: !agent.work.cleanup_debt.is_empty(),
                    resolved_skills: agent.work.resolved_skills.is_some(),
                    warm_conversation_id: agent.work.warm_conversation_id.is_some(),
                    live_skills: !agent.work.live_skills.is_empty(),
                    conversation_id: agent.conversation.conversation_id.is_some(),
                    runtime_generation: agent.conversation.runtime_generation.is_some(),
                    active_turn: agent.conversation.active_turn.is_some(),
                    operation: agent.conversation.operation.is_some(),
                    queued_messages: !agent.conversation.queued_messages.is_empty(),
                    ready_at: agent.ready_at.is_some(),
                },
                markers: &journal.0,
                arrays: &journal.1,
            }
        }
        DerivePurgeKey(_) => {
            expected = lease
                .effect_keys(agent.id.as_str())
                .supervisor_operation_key("purge_agent_slot");
            DeleteReceiptCompletion::PurgeKey {
                expected: expected.as_str(),
            }
        }
        _ => return false,
    };
    let Some(evidence) = evidence else {
        return false;
    };
    matches!(
        check_claimed_delete_receipt(DeleteReceiptRead::Complete {
            subject,
            stored,
            evidence,
            completion,
        }),
        Accept
    )
}
