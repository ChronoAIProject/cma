use super::{
    agent_log_capture::Scope,
    agent_log_legacy_proof::{agent_at, UnansweredStore},
};
use cma_core_store::{
    agent_log_segments::{
        conversation::{rules::*, *},
        incarnation,
        writer_plan::AppendCapacity,
        TransactionLogError, FORMAT,
    },
    agent_log_storage::legacy_proof::LegacyProofStore as _,
    conversation_checkpoint_storage::{Publication, FIELD},
};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::OwnershipToken,
    ids::AgentId,
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandDispatch, CommandLane},
        store::{
            AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
            AgentReopenGuard, SandboxStoreError,
        },
        Agent, AgentLogEntry, AgentLogKind, AgentUpdateOutcome, ExternalApprovalResolution,
    },
};
use mongodb::{
    bson::{doc, serialize_to_bson, Document},
    ClientSession, Collection,
};

type Applied<T> = Result<T, TransactionLogError>;

const NOW: &str = "2026-12-31T00:00:00Z";
const CONVERSATION: &str = "fixture-conversation";
pub(super) const UPDATE: &str = "93111111-1111-4111-8111-111111111112";
pub(super) const TURN: u64 = 3;

fn done<'a>(store: &'a UnansweredStore, effect: &'static str) -> BoxFuture<'a, Applied<()>> {
    Box::pin(async move {
        store.effect(effect);
        Ok(())
    })
}

/// Every lent work only names itself, in the order in which it is asked for.
impl ConversationStore for UnansweredStore {
    fn adopts_segments(&self) -> bool {
        self.bounded_log_enabled(&AgentId("agt_fixture".into()))
    }
    fn owns_agents(&self) -> bool {
        self.bounded_log_enabled(&AgentId("agt_fixture".into()))
    }
    fn command_orders(&self) -> &Collection<Document> {
        unreachable!("no turn policy is settled here")
    }
    fn fence_owner<'a>(
        &'a self,
        _: &'a OwnershipToken,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        done(self, "owner")
    }
    fn require_owner<'a>(
        &'a self,
        _: &'a AgentId,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        done(self, "read owner")
    }
    fn retain_turn_timeout<'a>(
        &'a self,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, mongodb::error::Result<()>> {
        unreachable!("no fixture has a turn timeout")
    }
    fn sequence_interrupt(
        _: &Document,
        _: &Agent,
        _: &AgentConversationMutation,
    ) -> Option<Box<AgentConversationMutation>> {
        None
    }
    fn record_passed_output(
        _: &Document,
        _: &Agent,
        _: &Agent,
        _: &[AgentLogKind],
        _: &mut Document,
    ) {
    }
    fn validate_mutation(
        _: &Agent,
        last: u64,
        mutation: &AgentConversationMutation,
    ) -> Result<(), SandboxStoreError> {
        if mutation.expected_last_seq == last {
            Ok(())
        } else {
            Err(SandboxStoreError::SequenceConflict)
        }
    }
    fn validate_preconditions<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a AgentConversationMutation,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        done(self, "preconditions")
    }
    fn fence_and_validate<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a AgentConversationMutation,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        done(self, "work fence")
    }
    fn bind_domain<'a>(
        &'a self,
        _: &'a Agent,
        _: Option<u64>,
        _: &'a AgentConversationMutation,
        _: bool,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<Option<CommandDispatch>>> {
        Box::pin(async {
            self.effect("domain");
            Ok(None)
        })
    }
    fn publish_unsegmented<'a>(
        &'a self,
        publication: UnsegmentedPublication<'a>,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<ConversationReceipt>> {
        self.effect(match (publication.conversation, &publication.checkpoint) {
            (true, None) => "conversation",
            (false, None) => "carried",
            (false, Some(Publication::Live(_))) => "live",
            (false, Some(Publication::Settlement(_))) => "settlement",
            (true, Some(_)) => unreachable!("the ordinary writer installs no checkpoint"),
        });
        let mutation = publication.mutation;
        Box::pin(async move {
            Ok(ConversationReceipt {
                segmented: None,
                command_dispatch: None,
                agent: mutation.agent.clone(),
                logs: conversation_logs(mutation)?,
            })
        })
    }
    fn enqueue_suggestions<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a [AgentLogEntry],
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        done(self, "suggestions")
    }
    fn checkpoint_lease_record(_: &Document, update: &str) -> Document {
        doc! { "update_id": update }
    }
    fn require_checkpoint_replay(
        authority: ReplayAuthority<'_>,
        actual: &Agent,
        _: &Document,
        _: &AgentMessageCheckpoint,
        _: &AgentMessageCheckpoint,
    ) -> Result<(), SandboxStoreError> {
        if authority.expected == actual {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        }
    }
    fn replay(
        stored: Option<&AgentMessageCheckpoint>,
        next: &AgentMessageCheckpoint,
    ) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
        let same = stored.filter(|stored| stored.update_id == next.update_id);
        Ok(same.map(|stored| stored.outcome.clone()))
    }
    fn replay_at_anchor(
        stored: Option<&AgentMessageCheckpoint>,
        next: &AgentMessageCheckpoint,
    ) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
        Self::replay(
            stored.filter(|stored| stored.after_seq == next.after_seq),
            next,
        )
    }
    fn update_checkpoint_metadata<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a Document,
        update: Document,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        let fence = doc! { "$inc": { "agent_message_replay_fence": 1_i64 } };
        assert_eq!(update, fence);
        done(self, "replay fence")
    }
    fn write_checkpoint<'a>(
        &'a self,
        _: &'a Agent,
        row: Option<&'a Document>,
        _: &'a AgentMessageCheckpoint,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        done(
            self,
            match row {
                Some(_) => "checkpoint on the read row",
                None => "checkpoint after the publication",
            },
        )
    }
    fn fence_reopened<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a AgentReopenGuard,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        done(self, "reopened")
    }
    fn preserve_capacity_prefix<'a>(
        &'a self,
        _: &'a Document,
        _: &'a AgentConversationCapacitySettlement,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        unreachable!("no capacity is settled here")
    }
    fn settle_closed_turn<'a>(
        &'a self,
        _: &'a Agent,
        completed: Option<u64>,
        _: &'a ConversationReceipt,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        done(
            self,
            match completed {
                Some(turn) => {
                    assert_eq!(turn, TURN);
                    "completed turn"
                }
                None => "closed turn",
            },
        )
    }
    fn write_settled_command<'a>(
        &'a self,
        _: &'a AdmittedAgentCommand,
        _: u64,
        _: &'a CommandLane,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>> {
        unreachable!("no turn policy is settled here")
    }
}

/// The stored legacy row of an Agent in its third turn.
pub(super) fn row(last: u64) -> Document {
    doc! {
        "last": last as i64, "document_schema_version": 1_i64,
        "conversation": CONVERSATION, "turn": TURN as i64,
    }
}

/// The same row after its log was taken into segments.
pub(super) fn in_segments(mut row: Document) -> Document {
    let agent = conversing(row.get_i64("last").unwrap() as u64);
    row.extend(doc! {
        "document_schema_version": 2_i64, "agent_log_format": FORMAT,
        "agent_log_incarnation": incarnation(&agent), "agent_log_head_revision": 1_i64,
    });
    row
}

/// The Agent that the fixture reads from this row.
pub(super) fn conversing(last: u64) -> Agent {
    let mut agent = agent_at(last);
    agent.conversation.conversation_id = Some(CONVERSATION.into());
    agent.conversation.active_turn = Some(TURN);
    agent
}

/// Append these entries to the log of `next`, whose head is already after them.
pub(super) fn mutation(next: Agent, agent_logs: Vec<AgentLogKind>) -> AgentConversationMutation {
    AgentConversationMutation {
        settings_fence: None,
        command_claim: None,
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: None,
        expected_agent_revision: next.revision,
        expected_last_seq: next.conversation.last_seq - agent_logs.len() as u64,
        runtime_generation: 4,
        agent: next,
        appended_at: NOW.into(),
        agent_logs,
    }
}

/// The checkpoint of an update that ends at the head of this Agent.
pub(super) fn checkpoint(agent: &Agent, update: &str) -> AgentMessageCheckpoint {
    AgentMessageCheckpoint {
        version: 1,
        update_id: update.into(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: CONVERSATION.into(),
        runtime_generation: 4,
        active_turn: agent.conversation.active_turn,
        after_seq: agent.conversation.last_seq,
        assembly: Default::default(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: None,
    }
}

pub(super) fn holding(mut row: Document, checkpoint: &AgentMessageCheckpoint) -> Document {
    row.insert(FIELD, serialize_to_bson(checkpoint).unwrap());
    row
}

pub(super) fn answer<T>(result: Applied<T>) -> &'static str {
    match result {
        Ok(_) => "stored",
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict)) => "conflict",
        Err(TransactionLogError::Domain(SandboxStoreError::NotFound)) => "absent",
        Err(TransactionLogError::Domain(SandboxStoreError::Unavailable(detail))) => {
            if detail.contains("no exact original segmented publication receipt") {
                "unproved"
            } else {
                "unavailable"
            }
        }
        Err(TransactionLogError::Domain(_)) => "refused",
        Err(TransactionLogError::Driver(_)) => "driver",
    }
}

pub(super) fn turn_completed() -> AgentLogKind {
    AgentLogKind::TurnCompleted {
        turn_sequence: TURN,
    }
}

#[test]
fn each_source_has_its_own_plan() {
    use InstalledCheckpoint::{Carried, Live, Settlement};
    let plan = |source: Source<u8>| {
        let plan = source_plan(&source);
        let only = (plan.conversation, plan.during_restart, plan.ordinary);
        (only, plan.installs)
    };
    let ordinary = (false, false, true);
    assert_eq!(plan(Source::Conversation), ((true, false, true), Carried));
    assert_eq!(plan(Source::Checkpoint), ((false, true, true), Carried));
    assert_eq!(plan(Source::Live(1)), (ordinary, Live));
    assert_eq!(plan(Source::StaleTurn), (ordinary, Settlement));
    let policy = (false, false, false);
    assert_eq!(plan(Source::TurnPolicy), (policy, Settlement));
}

#[test]
fn a_restarting_agent_takes_only_a_checkpoint() {
    for (during_restart, restarting, open) in [
        (true, true, true),
        (true, false, true),
        (false, false, true),
        (false, true, false),
    ] {
        assert_eq!(publication_open(during_restart, restarting), open);
    }
}

#[test]
fn the_format_or_an_adoption_selects_the_writer() {
    for (segmented, adoption) in [(true, false), (false, true), (true, true)] {
        assert!(uses_segments(segmented, adoption));
    }
    assert!(!uses_segments(false, false));
}

#[test]
fn only_a_full_segment_settles_capacity() {
    use {CapacityAnswer as Answer, CapacityProbe as Probe};
    assert_eq!(capacity_answer(Probe::Fits), Answer::Conflict);
    assert_eq!(capacity_answer(Probe::Exceeded), Answer::Settle);
    assert_eq!(capacity_answer(Probe::Failed), Answer::Failed);
}

#[test]
fn only_a_full_segment_is_a_capacity_answer() {
    // Both answers of a planner that could place the entries mean that they fit.
    assert_eq!(capacity_probe(&Ok(false)), CapacityProbe::Fits);
    assert_eq!(capacity_probe(&Ok(true)), CapacityProbe::Fits);
    let full = Err(SandboxStoreError::AgentLogCapacityExceeded);
    assert_eq!(capacity_probe(&full), CapacityProbe::Exceeded);
    for other in [
        SandboxStoreError::Conflict,
        SandboxStoreError::SequenceConflict,
        SandboxStoreError::NotFound,
        SandboxStoreError::Corrupt("head".into()),
        SandboxStoreError::Unavailable("gate".into()),
    ] {
        assert_eq!(capacity_probe(&Err(other)), CapacityProbe::Failed);
    }
}

#[test]
fn only_a_settlement_or_finished_text_uses_the_reserve() {
    assert_eq!(batch_capacity(false, false), AppendCapacity::Normal);
    for (settlement, spliced) in [(true, false), (false, true), (true, true)] {
        let reserve = batch_capacity(settlement, spliced);
        assert_eq!(reserve, AppendCapacity::StopOrFailure);
    }
}

#[test]
fn only_added_entries_change_the_mutation() {
    assert!(text_was_finished(2, 3));
    assert!(text_was_finished(0, 1));
    assert!(!text_was_finished(2, 2));
    assert!(!text_was_finished(2, 1));
}

#[test]
fn a_checkpoint_needs_the_token_of_its_agent() {
    let fence = |owned, token| writer_fence(owned, token, "agt_fixture");
    assert_eq!(fence(true, Some("agt_fixture")), WriterFence::Held);
    for token in [None, Some("agt_other"), Some(""), Some("agt_fixture ")] {
        assert_eq!(fence(true, token), WriterFence::Conflict);
        assert_eq!(fence(false, token), WriterFence::Unowned);
    }
}

#[test]
fn only_the_same_update_answers_a_replay() {
    assert!(answers_replay(true, Some(UPDATE), UPDATE));
    assert!(!answers_replay(false, Some(UPDATE), UPDATE));
    assert!(!answers_replay(true, Some("another"), UPDATE));
    assert!(!answers_replay(true, None, UPDATE));
}

#[test]
fn a_segmented_replay_needs_its_receipt() {
    use ReplayProof::{Open, Proved, Unproved};
    let proof = |mutation, segmented, recorded| {
        replay_proof(ReplayFacts {
            mutation,
            segmented,
            recorded,
        })
    };
    assert_eq!(proof(false, None, None), Proved);
    assert_eq!(proof(true, None, None), Open);
    assert_eq!(proof(true, Some(false), None), Proved);
    assert_eq!(proof(true, Some(true), None), Open);
    assert_eq!(proof(true, Some(true), Some(true)), Proved);
    assert_eq!(proof(true, Some(true), Some(false)), Unproved);
}

#[test]
fn entries_follow_the_stored_head() {
    let mutation = mutation(conversing(6), vec![turn_completed(), AgentLogKind::Deleted]);
    let entries = conversation_logs(&mutation).unwrap();
    let sequences: Vec<_> = entries.iter().map(|entry| entry.seq).collect();
    assert_eq!(sequences, [5, 6]);
    assert!(entries
        .iter()
        .all(|entry| entry.agent_id == mutation.agent.id && entry.appended_at == NOW));
    assert_eq!(entries[0].kind, turn_completed());
    assert_eq!(entries[1].kind, AgentLogKind::Deleted);

    let mut last = mutation.clone();
    last.expected_last_seq = u64::MAX;
    let refused = conversation_logs(&last);
    assert!(matches!(refused, Err(SandboxStoreError::SequenceConflict)));
}

#[test]
fn a_publication_is_named_by_its_whole_request() {
    let current = conversing(4);
    let change = mutation(conversing(5), vec![turn_completed()]);
    let next = checkpoint(&change.agent, UPDATE);
    let prepared = prepare_mutation(&row(4), &current, &change, None).unwrap();
    assert!(!prepared.spliced());
    assert_eq!(prepared.logs, conversation_logs(&change).unwrap());

    let named = identity(prepared.effective(), false, None).unwrap();
    assert_eq!(named.key, "conversation:5:4");
    assert_eq!(named.appended_at, NOW);
    let same = identity(&change, false, None).unwrap();
    assert_eq!(same.fingerprint, named.fingerprint);
    let mut later = change.clone();
    later.appended_at = "2026-12-31T00:00:01Z".into();
    for other in [
        identity(&change, true, None),
        identity(&change, false, Some(&next)),
        identity(&later, false, None),
    ] {
        assert_ne!(other.unwrap().fingerprint, named.fingerprint);
    }
    // The result is what is stored, so the time of the request is no part of it.
    let result = result_digest(&change, None).unwrap();
    assert_eq!(result_digest(&later, None).unwrap(), result);
    assert_ne!(result_digest(&change, Some(&next)).unwrap(), result);
}

#[tokio::test]
async fn an_absent_agent_is_reported() {
    let store = UnansweredStore::new(true).await;
    let mut scope = Scope::without_row(&store).await;
    let change = mutation(conversing(5), vec![turn_completed()]);
    let source = PublicationSource::Conversation;
    let result = apply(source, &store, &change, None, None, None, &mut scope).await;
    assert_eq!(answer(result), "absent");
    let next = checkpoint(&conversing(4), UPDATE);
    let id = &change.agent.id;
    let read = read_and_fence_checkpoint(&store, id, None, &next, &mut scope).await;
    assert_eq!(answer(read), "absent");
    assert!(store.effects().is_empty());
}

#[tokio::test]
async fn only_the_owner_fences_a_checkpoint_writer() {
    let token = |id: &str| OwnershipToken {
        agent_id: AgentId(id.into()),
        instance_id: "member".into(),
        epoch: 2,
        protocol: 1,
    };
    let (own, other) = (token("agt_fixture"), token("agt_other"));
    let id = &own.agent_id;
    for (owned, owner, expected, effects) in [
        (true, Some(&own), "stored", &["owner"][..]),
        (true, Some(&other), "conflict", &[]),
        (true, None, "conflict", &[]),
        (false, Some(&other), "stored", &[]),
        (false, None, "stored", &[]),
    ] {
        let store = UnansweredStore::new(owned).await;
        let mut scope = Scope::without_row(&store).await;
        let fenced = fence_checkpoint_writer(&store, id, owner, &mut scope).await;
        assert_eq!(answer(fenced), expected);
        assert_eq!(store.effects(), effects);
    }
}

#[tokio::test]
async fn a_repeated_update_writes_its_replay_fence() {
    let store = UnansweredStore::new(true).await;
    let (current, changed) = (conversing(4), conversing(5));
    let stored = checkpoint(&current, UPDATE);
    let later = checkpoint(&current, "93111111-1111-4111-8111-111111111113");
    let mut scope = Scope::with_row(&store, Some(holding(row(4), &stored))).await;
    let authority = |expected| {
        Some(ReplayAuthority {
            expected,
            capacity: false,
            repair_anchor: false,
        })
    };
    for (authority, next, expected, effects) in [
        (
            authority(&current),
            &stored,
            "stored",
            &["replay fence"][..],
        ),
        (authority(&changed), &stored, "conflict", &[]),
        (authority(&current), &later, "stored", &[]),
        (None, &stored, "stored", &[]),
    ] {
        let id = &current.id;
        let read = read_and_fence_checkpoint(&store, id, authority, next, &mut scope).await;
        if let Ok((_, agent, checkpoint)) = &read {
            assert_eq!(agent, &current);
            assert_eq!(checkpoint.as_ref(), Some(&stored));
        }
        assert_eq!(answer(read), expected);
        assert_eq!(store.effects(), effects);
    }
}

#[tokio::test]
async fn a_publication_goes_to_the_writer_of_its_format() {
    let store = UnansweredStore::new(true).await;
    let change = mutation(conversing(5), vec![turn_completed()]);
    let next = checkpoint(&change.agent, UPDATE);
    let approval = AgentLogKind::ExternalApprovalResolved {
        approval_id: "approval".into(),
        provider: "provider".into(),
        turn_sequence: TURN,
        revision: 1,
        resolution: ExternalApprovalResolution::TimedOut,
    };
    let approved = mutation(conversing(5), vec![approval]);
    let mut restarting = row(4);
    restarting.insert("restarting", true);
    let segmented = in_segments(row(4));
    use Source::{Checkpoint, Conversation, StaleTurn, TurnPolicy};
    let carried = Some(&next);
    for (source, row, change, checkpoint, expected, effects) in [
        (
            Conversation,
            row(4),
            &change,
            None,
            "stored",
            &["conversation"][..],
        ),
        (Checkpoint, row(4), &change, carried, "stored", &["carried"]),
        (
            StaleTurn,
            row(4),
            &change,
            carried,
            "stored",
            &["settlement"],
        ),
        (
            TurnPolicy,
            row(4),
            &change,
            carried,
            "stored",
            &["settlement"],
        ),
        // A settlement installs its own checkpoint and cannot do without it.
        (StaleTurn, row(4), &change, None, "conflict", &[]),
        // Only a checkpoint is stored during a restart.
        (
            Conversation,
            restarting.clone(),
            &change,
            None,
            "conflict",
            &[],
        ),
        (
            StaleTurn,
            restarting.clone(),
            &change,
            carried,
            "conflict",
            &[],
        ),
        (
            Checkpoint,
            restarting,
            &change,
            carried,
            "stored",
            &["carried"],
        ),
        // Only the turn policy resolves an external approval.
        (Conversation, row(4), &approved, None, "conflict", &[]),
        (StaleTurn, row(4), &approved, carried, "conflict", &[]),
        (
            TurnPolicy,
            row(4),
            &approved,
            carried,
            "stored",
            &["settlement"],
        ),
        // A segmented log never reaches the writer without segments.
        (Conversation, segmented, &change, None, "driver", &[]),
        // A row without a format is no legacy row.
        (
            Conversation,
            doc! { "last": 4_i64 },
            &change,
            None,
            "refused",
            &[],
        ),
    ] {
        let mut scope = Scope::with_row(&store, Some(row)).await;
        let result = apply(source, &store, change, None, checkpoint, None, &mut scope).await;
        assert_eq!(answer(result), expected);
        assert_eq!(store.effects(), effects);
    }

    // The live recorder lends the row that it read, and the scope has none.
    let mut scope = Scope::without_row(&store).await;
    let mut lent = row(4);
    let source = Source::Live(&mut lent);
    let result = apply(source, &store, &change, None, carried, None, &mut scope).await;
    let receipt = result.ok().unwrap();
    assert_eq!(receipt.agent, change.agent);
    assert_eq!(receipt.logs, conversation_logs(&change).unwrap());
    assert_eq!(store.effects(), ["live"]);
    assert!(lent.is_empty());
}
