//! Publish the sign-in request of a running Open before its Agent is ready.
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::Confirmed;
use layer2_core::{
    profiles::content_digest,
    sandbox::{
        lifecycle::{ActiveOpLease, OpExecPhase},
        store::{apply_agent_sign_in, AgentStartupClaim, AgentWorkMutation, SandboxStoreError},
        Agent, AgentCleanupDebt, AgentLogEntry, AgentLogKind, FirstMessageDelivery, Sandbox,
        SandboxSignInState, Workspace,
    },
};
use layer3_adapter::wire::v4::OpenAgentSignInNotice;
use mongodb::bson::{doc, Bson, Document};
use tokio::time::Instant;

use super::{
    evidence::{
        encoded, matches_startup_record, notice_log_matches,
        rules::{pinned_by_startup, NumbersRefusal},
        stored_notice, too_large,
    },
    NOTICE,
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_log_segments::{
        log_store::{core_store, AgentLogs},
        publication,
        read_observation::ReadPort,
        startup_failure::{
            application::{
                AgentProof, CheckSkills, ClaimedRows, ReadCommand, ReadLog, RecordSaved,
                StartingLog,
            },
            attempt::{await_attempt, rules::final_commit, transient, OpenSession},
            claim::StartupCustody,
            claim_rules::hold_admitted,
            projection::{
                classification::{invalid, unavailable, ApplyError},
                publish_starting_change,
            },
        },
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
        writer_plan::AppendCapacity,
    },
    agent_log_storage::{
        legacy_proof::rules::agent_unchanged, publication_admission::PublicationIdentity,
    },
    conversation_checkpoint_storage::carry_fields,
    conversation_terminal_text::rules::next_sequence,
    guarded::{check_fence, lifecycle_admission_filter, GuardedWriteError},
    sandbox_storage::{
        agent_records::agent_replacement_fields,
        retirement_receipt::TRANSACTION_ATTEMPTS,
        sandbox_records::{sandbox_replacement_fields, SandboxRowSchema},
    },
    sandbox_transactions::operation_phase_rules::fence_refusal,
    startup_open::matches_new_skill_pin,
    transaction_terminal::{
        publication::commit_transaction, with_member_permit, GuardedSession, GuardedTerminal,
    },
};

#[doc(hidden)]
pub mod rules;
use rules::{
    agent_since, new_first_message, new_message_waits, notice_answer, notice_end, notice_replay,
    position_with_notice, replay_step, workspace_follows, AgentSince, NewMessage, NoticeEnd,
    NoticeField, NoticeReplay, ReplayStep,
};

/// What a sign-in notice asks of the application.
pub struct NoticeSteps<A> {
    pub open_session: OpenSession<A>,
    pub claimed: ClaimedRows<A>,
    pub read_command: ReadCommand<A>,
    pub complete_log: ReadLog<A>,
    pub sandbox_rows: SandboxRowSchema,
    pub record_saved: RecordSaved<A>,
}

/// The Sandbox rows that a change of the sign-in state writes and meters.
pub struct SignInRows<'c, A, P> {
    pub store: AgentLogs<'c, A, P>,
    pub schema: SandboxRowSchema,
    pub record_saved: RecordSaved<A>,
}

/// The first notice of a startup with the rows that it was checked against.
struct FirstNotice<'a> {
    row: &'a Document,
    current: &'a Agent,
    sandbox: &'a Sandbox,
    /// The stored Open request with its receiver.
    open: &'a Document,
    open_digest: &'a str,
    kind: AgentLogKind,
    digest: &'a str,
}

impl StartupCustody<'_> {
    // formal: core — Publish the sign-in request while its Open runs, or confirm the one that is stored. | tokio clock and MongoDB driver | Each attempt has its own session and names its own rule, notice_end. | agent_log_segments::startup_failure::claim_rules::hold_admitted
    pub async fn publish_notice<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        steps: &NoticeSteps<A>,
        notice: &OpenAgentSignInNotice,
        deadline: Instant,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let member = &self.claim.lease.owner_member;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            await_attempt(deadline, attempt).await?;
            let (mut session, admission) =
                (steps.open_session)(store.application, member, deadline, "startup_open_notice")
                    .await?;
            let published = self.notice_attempt(store, steps, &mut session, notice);
            if let Some(confirmed) = with_member_permit(admission, published).await? {
                return Ok(confirmed);
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    // formal: core — Write one notice in its own transaction, and commit a repeated one too. | MongoDB driver | The commit names its own rule, final_commit, and its answer notice_answer. The abort before a repeat is not confirmed. | agent_log_segments::startup_failure::notice::publication::rules::notice_end
    async fn notice_attempt<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        steps: &NoticeSteps<A>,
        session: &mut GuardedSession,
        notice: &OpenAgentSignInNotice,
    ) -> Result<Option<Confirmed<()>>, SandboxStoreError> {
        let mut scope = TransactionScope::start(session)
            .await
            .map_err(unavailable)?;
        let written = self.write_notice(store, steps, &mut scope, notice).await;
        let session = scope.release();
        let confirmed = match notice_end(written, transient) {
            NoticeEnd::Commit(confirmed) => confirmed,
            NoticeEnd::Again => {
                let _ = session.abort_guarded().await;
                return Ok(None);
            }
            NoticeEnd::Abort(refused) => {
                session.abort_guarded().await.map_err(unavailable)?;
                return refused.map(Some).map_err(ApplyError::into_store);
            }
        };
        let committed = final_commit(commit_transaction(session).await).map_err(unavailable)?;
        let current = (self.scope_is_current)();
        Ok(notice_answer(committed, confirmed, || current))
    }

    // formal: core — Check the operation, its fence, its Agent and its parents before any write. | BSON and MongoDB driver | The Agent and the Workspace name their own rules, agent_since and workspace_follows. The first missing fact supersedes the notice. | agent_log_segments::startup_failure::claim_rules::hold_admitted
    async fn write_notice<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        steps: &NoticeSteps<A>,
        scope: &mut TransactionScope<'_>,
        notice: &OpenAgentSignInNotice,
    ) -> Result<Confirmed<()>, ApplyError> {
        let (claim, lease) = (self.claim, &self.context.lease);
        let same_lease = || claim.lease == *lease;
        let claimed = || self.matches_claim_in_phase(OpExecPhase::Executing);
        let current = (self.scope_is_current)();
        if !hold_admitted(claim.lease.phase, same_lease, claimed, || current) {
            return Ok(Confirmed::Superseded);
        }
        let (agents, id, fence) = (store.agents, claim.agent.id.as_str(), lease.op_fence);
        let held = check_fence(agents, scope.session(), id, fence).await?;
        if let Some(refused) = fence_refusal(held) {
            return Ok(refused);
        }
        let live = self.lease_filter()?;
        let filter = lifecycle_admission_filter(id, Some(fence), "starting", live)?;
        let Some(row) = scope.find_one(agents, filter.clone()).await? else {
            return Ok(Confirmed::Superseded);
        };
        let open = self.bind_open_pin(&row, &self.reservation()?)?;
        let Ok(open_digest) = open.get_str("open_payload_sha256") else {
            return Ok(Confirmed::Superseded);
        };
        let current = P::read_agent(&row)?;
        let kind = AgentLogKind::SignInRequired {
            url: notice.url.clone(),
            code: notice.code.clone(),
            message: notice.message.clone(),
        };
        let digest = content_digest(&kind).map_err(invalid)?;
        let replay = self.stored_replay(&row, open_digest, current.revision)?;
        if !matches_notice_agent(
            store.application,
            steps,
            scope,
            &row,
            &current,
            claim,
            replay,
        )
        .await?
        {
            return Ok(Confirmed::Superseded);
        }
        let hold = &steps.claimed.parents;
        let parents = self.pin_parents(store.application, hold, scope, &current, workspace_reused);
        let Some(parents) = parents.await? else {
            return Ok(Confirmed::Superseded);
        };
        if let Some(witness) = replay {
            let state = parents.sandbox.credential.sign_in;
            return confirm_replay(store, scope, &current, witness, &digest, state).await;
        }
        let first = FirstNotice {
            row: &row,
            current: &current,
            sandbox: &parents.sandbox,
            open: &open,
            open_digest,
            kind,
            digest: &digest,
        };
        self.append_notice(store, steps, scope, first, filter)
            .await?;
        Ok(Confirmed::Applied(()))
    }

    // formal: core — Return the notice that this startup stored for the same Open. | BSON | A missing field and a number beyond BSON keep their own text. | agent_log_segments::startup_failure::notice::publication::rules::notice_replay
    fn stored_replay<'a>(
        &self,
        row: &'a Document,
        open_digest: &str,
        reached: u64,
    ) -> Result<Option<&'a Document>, ApplyError> {
        let witness = stored_witness(row)?;
        let lease = &self.context.lease;
        let stored = witness.map(stored_notice);
        let (operation, origin) = (lease.op_id.as_str(), lease.originating_fence());
        match notice_replay(stored.as_ref(), operation, origin, open_digest, reached) {
            NoticeReplay::New => Ok(None),
            NoticeReplay::Replay => Ok(witness),
            NoticeReplay::Conflict => Err(SandboxStoreError::Conflict.into()),
            NoticeReplay::Unreadable(field) => Err(unreadable(witness, field)),
            NoticeReplay::TooLarge(number) => Err(invalid(too_large(number, ""))),
        }
    }

    // formal: core — Append the sign-in request with the state of its Sandbox. | BSON and MongoDB driver | The Sandbox is written before the Agent and its log. The Agent is replaced only at the revision that was read. | conversation_terminal_text::rules::next_sequence
    async fn append_notice<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        steps: &NoticeSteps<A>,
        scope: &mut TransactionScope<'_>,
        first: FirstNotice<'_>,
        mut filter: Document,
    ) -> Result<(), ApplyError> {
        let (current, lease) = (first.current, &self.context.lease);
        let mut next = current.clone();
        next.revision =
            next_sequence(next.revision).ok_or_else(|| invalid("Agent revision overflow"))?;
        next.updated_at = layer2_core::now_rfc3339().max(current.updated_at.clone());
        next.conversation.last_seq =
            next_sequence(next.conversation.last_seq).ok_or(SandboxStoreError::SequenceConflict)?;
        let number = |value, field| signed(value, field).map_err(invalid);
        let witness = doc! {
            "operation_id": &lease.op_id,
            "originating_fence": number(lease.originating_fence(), "Agent originating fence")?,
            "open_payload_sha256": first.open_digest,
            "notice_sha256": first.digest,
            "prior_revision": number(current.revision, "Agent prior revision")?,
            "revision": number(next.revision, "Agent notice revision")?,
            "log_head": number(next.conversation.last_seq, "Agent notice sequence")?,
        };
        let log = AgentLogEntry {
            agent_id: current.id.clone(),
            seq: next.conversation.last_seq,
            appended_at: next.updated_at.clone(),
            kind: first.kind.clone(),
        };
        let open_key = first.open.get_str("open_action_key").map_err(invalid)?;
        // The sign-in check reads the Open of an Agent from its own record.
        let mut admitted = current.clone();
        let open = AgentCleanupDebt::open(open_key.to_owned(), first.open_digest.to_owned());
        admitted.work.cleanup_debt.push(open);
        let logs = vec![first.kind];
        let rows = SignInRows {
            store,
            schema: steps.sandbox_rows,
            record_saved: steps.record_saved,
        };
        record_sign_in(&rows, scope, first.sandbox, &admitted, &next, lease, logs).await?;
        let mut fields = agent_replacement_fields(&next)?;
        carry_fields(first.row, current, &next, &mut fields)?;
        fields.insert(NOTICE, &witness);
        filter.insert("revision", number(current.revision, "Agent revision")?);
        let key = self
            .context
            .keys()
            .supervisor_operation_key("startup_sign_in_notice");
        let operation = PublicationIdentity {
            key: key.to_string(),
            fingerprint: publication::request_digest(&witness)?,
            appended_at: next.updated_at.clone(),
        };
        let input = PublicationInput {
            operation: &operation,
            current,
            next: &next,
            logs: std::slice::from_ref(&log),
            capacity: AppendCapacity::Normal,
            result_digest: publication::result_digest(&witness)?,
        };
        let aggregate = AggregateUpdate { fields, filter };
        let starting = StartingLog {
            store,
            complete: steps.complete_log,
        };
        publish_starting_change(&starting, scope, first.row, input, aggregate).await
    }
}

// formal: blocked — Read the stored notice of a row. | BSON | A notice of another type is corrupt. | agent_startup_sign_in::a_startup_repeats_only_its_own_notice
fn stored_witness(row: &Document) -> Result<Option<&Document>, ApplyError> {
    match row.get(NOTICE) {
        Some(Bson::Document(witness)) => Ok(Some(witness)),
        Some(_) => Err(invalid("Agent sign-in notice is not a document")),
        None => Ok(None),
    }
}

// formal: blocked — Report a missing field of a stored notice in the words of its codec. | BSON | Decided by notice_replay. | agent_startup_sign_in::a_startup_repeats_only_its_own_notice
fn unreadable(witness: Option<&Document>, field: NoticeField) -> ApplyError {
    let witness = witness.cloned().unwrap_or_default();
    let refused = match field {
        NoticeField::Operation => witness.get_str("operation_id").err(),
        NoticeField::Revision => witness.get_i64("revision").err(),
        NoticeField::Prior => witness.get_i64("prior_revision").err(),
    };
    invalid(refused.map(|error| error.to_string()).unwrap_or_default())
}

// formal: core — Compare a Workspace with the claimed one but for its revision. | Layer 2 Workspace | A Workspace that is used again keeps every other field. | agent_log_segments::startup_failure::notice::publication::rules::workspace_follows
fn workspace_reused(held: &Workspace, claimed: &Workspace) -> bool {
    workspace_follows(held.revision, claimed.revision, || {
        let mut held = held.clone();
        held.revision = claimed.revision;
        held == *claimed
    })
}

// formal: core — Confirm a stored notice by the state of its Sandbox and by its row in the log. | BSON and MongoDB driver | The log is read only while the Sandbox still waits for the sign-in. | agent_log_segments::startup_failure::notice::publication::rules::replay_step
async fn confirm_replay(
    store: AgentLogs<'_, impl Sync, impl ReadPort>,
    scope: &mut TransactionScope<'_>,
    current: &Agent,
    witness: &Document,
    digest: &str,
    state: SandboxSignInState,
) -> Result<Confirmed<()>, ApplyError> {
    let required = matches!(state, SandboxSignInState::Required);
    let mut recorded = None;
    loop {
        match replay_step(required, recorded) {
            ReplayStep::ReadLog => {
                let found = notice_log_matches(store, scope, current, witness, digest).await?;
                recorded = Some(found);
            }
            ReplayStep::Replayed => return Ok(Confirmed::Replayed(())),
            ReplayStep::Conflict => return Err(SandboxStoreError::Conflict.into()),
        }
    }
}

/// The request is appended to the stored record, even if its owner renamed the Agent or wrote its
/// first message while the Open ran. Ready and rollback still compare their own records.
// formal: core — Compare the stored Agent with the claimed one and with what its owner may have changed. | BSON, MongoDB driver and the application's skill policy | A new first message names its own rule, new_message_waits, and the position position_with_notice. | agent_log_segments::startup_failure::notice::publication::rules::agent_since
async fn matches_notice_agent<A>(
    store: &A,
    steps: &NoticeSteps<A>,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
    replay: Option<&Document>,
) -> Result<bool, ApplyError> {
    let AgentProof {
        check_skills,
        read_binding,
    } = steps.claimed.agent;
    let bound = read_binding(store, current, scope.session()).await?;
    let claimed = &claim.agent;
    let same = matches_startup_record(row, current, claim, check_skills)?;
    match agent_since(same, claimed.revision, current.revision) {
        AgentSince::Claimed => return Ok(true),
        AgentSince::Other => return Ok(false),
        AgentSince::Later => {}
    }
    let mut expected = renamed(check_skills, row, current, claim)?;
    let first = |agent: &'_ Agent| agent.conversation.first_message.clone();
    let (before, now) = (first(claimed), first(current));
    if let Some(message) = new_first_message(before.as_ref(), now.as_ref()) {
        let command = (steps.read_command)(store, row, current, scope.session()).await?;
        if !new_message_waits(NewMessage {
            claimed_command: claim.first_command.is_some(),
            claimed_hold: claim.first_command_hold.is_some(),
            bound: bound.is_some(),
            pending: command.pending,
            queued: matches!(message.state, FirstMessageDelivery::Queued),
            attempt: message.attempt,
            recovery: message.recovery_generation,
        }) {
            return Ok(false);
        }
        expected.conversation.first_message = Some(message.clone());
        expected.conversation.last_seq = following(expected.conversation.last_seq)?;
    }
    let position = expected.conversation.last_seq;
    let head = replay.map(|witness| witness.get_i64("log_head").ok());
    expected.conversation.last_seq =
        position_with_notice(position, head).map_err(position_refused)?;
    same_agent(&expected, current)
}

// formal: core — Continue the claimed Agent at the title, the skills and the time of the stored one. | BSON, Open payload codec and the application's skill policy | A new title has its own log row. | agent_log_segments::startup_failure::notice::evidence::rules::pinned_by_startup
fn renamed(
    check_skills: CheckSkills,
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
) -> Result<Agent, ApplyError> {
    let mut expected = claim.agent.clone();
    expected.revision = current.revision;
    expected.updated_at.clone_from(&current.updated_at);
    let pinned = pinned_by_startup(claim.agent.work.resolved_skills.as_ref(), || {
        matches_new_skill_pin(row, current, claim, check_skills)
    })?;
    if pinned {
        let skills = &current.work.resolved_skills;
        expected.work.resolved_skills.clone_from(skills);
    }
    if !agent_unchanged(&expected.title, &current.title, |a, b| a == b) {
        expected.title.clone_from(&current.title);
        expected.conversation.last_seq = following(expected.conversation.last_seq)?;
    }
    Ok(expected)
}

// formal: core — Take the next position of the log. | SandboxStoreError | A full log is a sequence conflict. | conversation_terminal_text::rules::next_sequence
fn following(position: u64) -> Result<u64, SandboxStoreError> {
    next_sequence(position).ok_or(SandboxStoreError::SequenceConflict)
}

// formal: blocked — Report the refused position of a notice in its own words. | SandboxStoreError and Mongo kit integer conversion | Decided by position_with_notice. | agent_startup_sign_in::a_notice_adds_its_own_row_to_the_position
fn position_refused(refusal: NumbersRefusal) -> ApplyError {
    match refusal {
        NumbersRefusal::TooLarge(number) => invalid(too_large(number, "Agent notice sequence")),
        NumbersRefusal::LastRevision | NumbersRefusal::LastPosition => {
            SandboxStoreError::SequenceConflict.into()
        }
    }
}

// formal: core — Compare two Agents by their first message and by their complete records. | BSON | The record leaves out the binding of a first message. | agent_log_storage::legacy_proof::rules::agent_unchanged
fn same_agent(expected: &Agent, current: &Agent) -> Result<bool, ApplyError> {
    let (own, stored) = (&expected.conversation, &current.conversation);
    if !agent_unchanged(&own.first_message, &stored.first_message, |a, b| a == b) {
        return Ok(false);
    }
    let (own, stored) = (encoded(expected)?, encoded(current)?);
    Ok(agent_unchanged(&own, &stored, |a, b| a == b))
}

// formal: core — Write the sign-in state that this change of an Agent gives its Sandbox. | Layer 2 sign-in check, BSON and MongoDB driver | Layer 2 decides whether the state changes. The usage is metered after the write. | agent_access_requests::worker_rules::exactly_one_match
async fn record_sign_in<A: Sync, P: ReadPort>(
    rows: &SignInRows<'_, A, P>,
    scope: &mut TransactionScope<'_>,
    sandbox: &Sandbox,
    current: &Agent,
    next: &Agent,
    lease: &ActiveOpLease,
    agent_logs: Vec<AgentLogKind>,
) -> Result<(), ApplyError> {
    let mut admitted = current.clone();
    admitted.hydrate_operation_lease(Some(lease.clone()));
    let mutation = AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent: next.clone(),
        worktree: None,
        appended_at: next.updated_at.clone(),
        sandbox_event: None,
        agent_logs,
    };
    let Some(next) = apply_agent_sign_in(sandbox, &admitted, &mutation)? else {
        return Ok(());
    };
    let revision = signed(sandbox.revision, "Sandbox revision").map_err(invalid)?;
    let filter = doc! {"_id": sandbox.id.as_str(), "revision": revision, "status": "active"};
    let fields = sandbox_replacement_fields(&next, rows.schema)?;
    let update = doc! {"$set": fields};
    let sandboxes = core_store(rows.store).sandboxes();
    let written = scope.update_one(&sandboxes, filter, update).await?;
    if !exactly_one_match(written.matched_count) {
        return Err(SandboxStoreError::Conflict.into());
    }
    (rows.record_saved)(
        rows.store.application,
        scope.session(),
        &next,
        sandbox.revision,
    )
    .await
    .map_err(ApplyError::event)
}

// formal: no decision — Record that an Agent became ready without another sign-in request.
pub async fn record_sign_in_complete<A: Sync, P: ReadPort>(
    rows: &SignInRows<'_, A, P>,
    scope: &mut TransactionScope<'_>,
    sandbox: &Sandbox,
    current: &Agent,
    next: &Agent,
    lease: &ActiveOpLease,
) -> Result<(), GuardedWriteError> {
    record_sign_in(rows, scope, sandbox, current, next, lease, Vec::new())
        .await
        .map_err(ApplyError::into_guarded)
}
