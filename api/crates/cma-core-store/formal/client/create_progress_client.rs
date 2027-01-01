use cma_core_store::create_progress::rules::{
    agent_is_unpublished, answered_home_is_own, cold_progress_window, home_write_plan, late_answer_is_kept, late_answer_result, one_comparison, one_judgement, one_late, one_text,
    prepared_child_fence, prepared_workspace_is_own, progress_next, publication_time, published_profile,
    release_route, rollback_window, settled_work, undispatched_step, ColdProgress, CreateWork, PreparedLease,
    HomeWritePlan, ProgressNext, ProgressStep, PublishedProfile, StartingAgent, UndispatchedStep,
};
use cma_core_store::create_rollback::cold_receiver_rules::ReceiverRuntime;
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn only_a_rollback_asks_what_was_sent() {
        let rollback = rollback_window(OpExecPhase::FencingRollback);
        let executing = rollback_window(OpExecPhase::Executing);
        assert((rollback matches Some(operator) && operator@ == "$gte"@) && executing is None); // checks rollback_window_rule with create_progress_client::only_a_rollback_asks_what_was_sent in create_progress::an_unanswered_send_counts_from_the_deadline
    }

    pub fn a_marker_needs_an_unbound_home<E, F: FnOnce() -> Result<bool, E>>(read: F, Ghost(unbound): Ghost<Result<bool, E>>)
        requires read.requires(()), one_late(read), read.ensures((), unbound),
    {
        let unread = || -> (home: Result<bool, E>) requires false, { Ok(true) };
        let missing = undispatched_step(None, unread);
        let clear = undispatched_step(Some(false), unread);
        let marked = undispatched_step(Some(true), read);
        assert(missing == Ok::<_, E>(UndispatchedStep::Refuse) && clear == Ok::<_, E>(UndispatchedStep::Confirm) && marked == match unbound { Ok(true) => Ok::<_, E>(UndispatchedStep::ReadClaims), Ok(false) => Ok(UndispatchedStep::Refuse), Err(error) => Err(error) }); // checks undispatched_step_rule with create_progress_client::a_marker_needs_an_unbound_home in create_progress::a_marker_needs_an_unbound_home
    }

    pub fn a_retry_keeps_the_committed_time(committed: &str, proposed: &str, fault: u8) {
        let first = publication_time::<u8>(None, proposed);
        let retried = publication_time::<u8>(Some(Ok(committed)), proposed);
        let unreadable = publication_time::<u8>(Some(Err(fault)), proposed);
        assert(first == Ok::<&str, u8>(proposed) && retried == Ok::<&str, u8>(committed) && unreadable == Err::<&str, u8>(fault)); // checks publication_time_rule with create_progress_client::a_retry_keeps_the_committed_time in create_progress::a_retry_keeps_the_committed_time
    }

    pub fn a_settled_create_keeps_its_proof(digest: String, before: String, at: String) {
        let ghost (kept, time) = (digest, at);
        let settled = settled_work(CreateWork::<u8, u16, u32, u64> {
            authority_protocol: Some(2), execution: Some(3), prepared_installation_digest: Some(digest),
            retirement_credential_recovery: Some(4), ready_at: before, next_fence: 9, attempts: 5, lease: Some(6),
        }, at);
        assert(settled == CreateWork::<u8, u16, u32, u64> { authority_protocol: Some(2), execution: Some(3), prepared_installation_digest: Some(kept), retirement_credential_recovery: None, ready_at: time, next_fence: 9, attempts: 0, lease: None }); // checks settled_work_rule with create_progress_client::a_settled_create_keeps_its_proof in create_progress::a_settled_create_keeps_its_proof
    }

    pub fn a_prepared_child_starts_before_its_create() {
        let (historical, first, second, later) = (prepared_child_fence(1), prepared_child_fence(2), prepared_child_fence(3), prepared_child_fence(9));
        let (never, last) = (prepared_child_fence(0), prepared_child_fence(u64::MAX));
        assert(historical == 1 && first == 2 && second == 2 && later == 8 && never == 2 && last == 0xffff_ffff_ffff_fffe); // checks prepared_child_fence_rule with create_progress_client::a_prepared_child_starts_before_its_create in create_progress::a_prepared_child_starts_before_its_create
    }

    pub fn a_prepared_workspace_is_untouched(derived: &str, other: &str) requires derived@ != other@ {
        let admitted = PreparedLease { operation_id: derived, kind: MajorOpKind::CreateWorkspace, fence: 4, origin_fence: 4, phase: OpExecPhase::Executing };
        let own = prepared_workspace_is_own(admitted, derived, 5);
        let foreign = prepared_workspace_is_own(admitted, other, 5);
        let early = prepared_workspace_is_own(admitted, derived, 4);
        let taken_over = prepared_workspace_is_own(PreparedLease { fence: 5, ..admitted }, derived, 5);
        let readmitted = prepared_workspace_is_own(PreparedLease { fence: 5, origin_fence: 5, ..admitted }, derived, 5);
        let returned = prepared_workspace_is_own(PreparedLease { phase: OpExecPhase::FencingRollback, ..admitted }, derived, 5);
        let started = prepared_workspace_is_own(PreparedLease { kind: MajorOpKind::StartAgent, ..admitted }, derived, 5);
        assert(own && !foreign && !early && !taken_over && !readmitted && !returned && !started); // checks prepared_workspace_rule with create_progress_client::a_prepared_workspace_is_untouched in create_progress::a_prepared_workspace_is_untouched
    }

    pub fn a_prepared_agent_is_untouched<F: Copy + FnOnce() -> bool>(lease: F, held: bool)
        requires lease.requires(()), one_late(lease), lease.ensures((), held),
    {
        let fresh = StartingAgent { status: AgentStatus::Starting, stop_requested: false, has_conversation: false, has_runtime_generation: false };
        let own = agent_is_unpublished(fresh, lease);
        let ready = agent_is_unpublished(StartingAgent { status: AgentStatus::Ready, ..fresh }, lease);
        let stopped = agent_is_unpublished(StartingAgent { stop_requested: true, ..fresh }, lease);
        let spoken = agent_is_unpublished(StartingAgent { has_conversation: true, ..fresh }, lease);
        let started = agent_is_unpublished(StartingAgent { has_runtime_generation: true, ..fresh }, lease);
        assert(own == held && !ready && !stopped && !spoken && !started); // checks unpublished_agent_rule with create_progress_client::a_prepared_agent_is_untouched in create_progress::a_prepared_agent_is_untouched
    }

    pub fn only_the_same_profile_is_read<T: Copy, E, S: Copy + FnOnce(T, T) -> bool, C: FnOnce() -> Result<String, E>, B: FnOnce() -> Result<String, E>>(
        stored: T, expected: T, same: S, recorded: &str, content: C, broken: B, Ghost(digest): Ghost<String>, Ghost(error): Ghost<E>,
    )
        requires
            same.requires((expected, expected)), one_comparison(same, expected, expected), same.ensures((expected, expected), true),
            same.requires((stored, expected)), one_comparison(same, stored, expected), same.ensures((stored, expected), false),
            content.requires(()), one_text(content), content.ensures((), Ok(digest)),
            broken.requires(()), one_text(broken), broken.ensures((), Err(error)),
    {
        let unread = || -> (digest: Result<String, E>) requires false, { Ok(String::new()) };
        let read = published_profile(expected, expected, same, recorded, unread);
        let failed = published_profile(stored, expected, same, recorded, broken);
        let other = published_profile(stored, expected, same, recorded, content);
        assert(read == Ok::<_, E>(PublishedProfile::Same) && failed == Err::<PublishedProfile, E>(error) && other == Ok::<_, E>(if recorded@ == digest@ { PublishedProfile::Changed } else { PublishedProfile::Corrupt })); // checks published_profile_rule with create_progress_client::only_the_same_profile_is_read in create_progress::only_the_same_profile_is_read
    }

    pub fn an_answer_names_the_stored_home<H: Copy, S: FnOnce(H, H) -> bool>(answered: H, home: H, same: S, matches: bool)
        requires same.requires((answered, home)), one_comparison(same, answered, home), same.ensures((answered, home), matches),
    {
        let unread = |a: H, b: H| -> (same: bool) requires false, { true };
        let refused = answered_home_is_own(false, answered, home, unread);
        let own = answered_home_is_own(true, answered, home, same);
        assert(!refused && own == matches); // checks answered_home_rule with create_progress_client::an_answer_names_the_stored_home in create_progress::an_answer_names_the_stored_home
    }

    pub fn a_home_write_names_its_marker_and_answer<A: Copy, F: Copy + FnOnce(A) -> bool>(own: A, foreign: A, is_own: F)
        requires
            is_own.requires((own,)), one_judgement(is_own, own), is_own.ensures((own,), true),
            is_own.requires((foreign,)), one_judgement(is_own, foreign), is_own.ensures((foreign,), false),
    {
        let unread = |answer: A| -> (own: bool) requires false, { true };
        let unanswered = home_write_plan(None, unread);
        let answered = home_write_plan(Some(own), is_own);
        let refused = home_write_plan(Some(foreign), is_own);
        assert(unanswered is EitherMarker && answered == HomeWritePlan::SingleMarker(own) && refused is Refuse); // checks home_write_rule with create_progress_client::a_home_write_names_its_marker_and_answer in create_progress::a_home_write_names_its_marker_and_answer
    }

    pub fn an_unwritten_answer_is_kept() {
        let written = late_answer_is_kept(Some(TransitionOutcome::Applied));
        let superseded = late_answer_is_kept(Some(TransitionOutcome::Superseded));
        let stale = late_answer_is_kept(Some(TransitionOutcome::StaleFence));
        let failed = late_answer_is_kept(None);
        assert(!written && superseded && stale && failed); // checks late_answer_rule with create_progress_client::an_unwritten_answer_is_kept in create_progress::an_unwritten_answer_is_kept
    }

    pub fn a_lost_custody_supersedes_the_create(written: Result<TransitionOutcome, u8>) {
        let lost = late_answer_result(written, TransitionOutcome::Superseded);
        let kept = late_answer_result(written, TransitionOutcome::Applied);
        let stale = late_answer_result(written, TransitionOutcome::StaleFence);
        assert(lost == Ok::<_, u8>(TransitionOutcome::Superseded) && kept == written && stale == written); // checks late_answer_result_rule with create_progress_client::a_lost_custody_supersedes_the_create in create_progress::an_unwritten_answer_is_kept
    }

    pub fn progress_is_the_next_revision(own: &str, other: &str, generation: u64, boot: &str) requires own@ != other@ {
        let next = ColdProgress { phase: OpExecPhase::Executing, sandbox_id: own, runtime_generation: generation, stored_revision: 6,
            next_sandbox_id: own, next_status: SandboxStatus::Provisioning, next_revision: 7, next_runtime: None };
        let runtime = ReceiverRuntime { provision_generation: Some(generation), boot_id: None };
        let first = cold_progress_window(next);
        let started = cold_progress_window(ColdProgress { next_runtime: Some(runtime), ..next });
        let ungenerated = cold_progress_window(ColdProgress { next_runtime: Some(ReceiverRuntime { provision_generation: None, ..runtime }), ..next });
        let booted = cold_progress_window(ColdProgress { next_runtime: Some(ReceiverRuntime { boot_id: Some(boot), ..runtime }), ..next });
        let ghost bytes = boot.spec_bytes();
        let ghost lower_hex = bytes.len() == 32 && forall|i: int| 0 <= i < 32 ==> 48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102;
        let returned = cold_progress_window(ColdProgress { phase: OpExecPhase::FencingRollback, ..next });
        let foreign = cold_progress_window(ColdProgress { next_sandbox_id: other, ..next });
        let running = cold_progress_window(ColdProgress { next_status: SandboxStatus::Active, ..next });
        let repeated = cold_progress_window(ColdProgress { next_revision: 6, ..next });
        let skipped = cold_progress_window(ColdProgress { next_revision: 8, ..next });
        let wrapped = cold_progress_window(ColdProgress { stored_revision: u64::MAX, next_revision: 0, ..next });
        assert((first matches Some(operator) && operator@ == "$lt"@) && started is Some && ungenerated is None && (booted is Some <==> lower_hex) && returned is None && foreign is None && running is None && repeated is None && skipped is None && wrapped is None); // checks cold_progress_rule with create_progress_client::progress_is_the_next_revision in create_progress::progress_is_the_next_revision
    }

    pub fn a_release_is_fenced_with_its_home(release: u64) {
        let (plain, laneless) = (release_route::<u64>(None, true), release_route::<u64>(None, false));
        let (fenced, unfenced) = (release_route(Some(release), true), release_route(Some(release), false));
        assert(!plain.initial_home && plain.fenced is None && !laneless.initial_home && laneless.fenced is None && fenced.initial_home && fenced.fenced == Some(release) && unfenced.initial_home && unfenced.fenced is None); // checks release_route_rule with create_progress_client::a_release_is_fenced_with_its_home in create_progress::a_release_is_fenced_with_its_home
    }

    pub fn only_an_attempt_without_effect_is_repeated(attempt: usize) requires attempt < 5 {
        let ghost last = attempt == 4;
        let transient = progress_next(ProgressStep::Failed { transient: true }, attempt, 5);
        let permanent = progress_next(ProgressStep::Failed { transient: false }, attempt, 5);
        let applied = progress_next(ProgressStep::Written(TransitionOutcome::Applied), attempt, 5);
        let superseded = progress_next(ProgressStep::Written(TransitionOutcome::Superseded), attempt, 5);
        let stale = progress_next(ProgressStep::Written(TransitionOutcome::StaleFence), attempt, 5);
        let refused = progress_next(ProgressStep::Refused, attempt, 5);
        let committed = progress_next(ProgressStep::Committed, attempt, 5);
        let aborted = progress_next(ProgressStep::CommitAborted, attempt, 5);
        let uncertain = progress_next(ProgressStep::CommitUncertain, attempt, 5);
        assert(transient == (if last { ProgressNext::ReturnFailure } else { ProgressNext::TryAgain }) && permanent is ReturnFailure && applied is Commit && superseded is ReturnRefusal && stale is ReturnRefusal && refused is ReturnRefusal && committed is Applied && aborted == (if last { ProgressNext::Unresolved } else { ProgressNext::TryAgain }) && uncertain is Unresolved); // checks progress_next_rule with create_progress_client::only_an_attempt_without_effect_is_repeated in create_progress::only_an_attempt_without_effect_is_repeated
    }

    #[allow(unused_imports)]
    use cma_core_store::create_progress::rules::*;

    /// The same inputs have one answer.
    proof fn undispatched_step_has_one_answer<E, Call1: FnOnce() -> Result<bool, E>>(
        has_marker: Option<bool>, home_is_unbound: Call1, one: Result<UndispatchedStep, E>, other: Result<UndispatchedStep, E>,
    )
        requires
            undispatched_step_answers(has_marker, home_is_unbound),
            undispatched_step_rule(has_marker, home_is_unbound, one),
            undispatched_step_rule(has_marker, home_is_unbound, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn agent_is_unpublished_has_one_answer<Call1: FnOnce() -> bool>(
        agent: StartingAgent, holds_lease: Call1, one: bool, other: bool,
    )
        requires
            holds_lease.requires(()), one_late(holds_lease),
            unpublished_agent_rule(agent, holds_lease, one),
            unpublished_agent_rule(agent, holds_lease, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn published_profile_has_one_answer<T, E, Call2: FnOnce(T, T) -> bool, Call4: FnOnce() -> Result<String, E>>(
        stored: T, expected: T, same: Call2, recorded_digest: &str, content_digest: Call4, one: Result<PublishedProfile, E>, other: Result<PublishedProfile, E>,
    )
        requires
            published_profile_answers(stored, expected, same, content_digest),
            published_profile_rule(stored, expected, same, recorded_digest, content_digest, one),
            published_profile_rule(stored, expected, same, recorded_digest, content_digest, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn answered_home_is_own_has_one_answer<H, Call3: FnOnce(H, H) -> bool>(
        accepted: bool, answered: H, home: H, same: Call3, one: bool, other: bool,
    )
        requires
            accepted ==> same.requires((answered, home)) && one_comparison(same, answered, home),
            answered_home_rule(accepted, answered, home, same, one),
            answered_home_rule(accepted, answered, home, same, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn home_write_plan_has_one_answer<A: Copy, Call1: FnOnce(A) -> bool>(
        answer: Option<A>, is_own: Call1, one: HomeWritePlan<A>, other: HomeWritePlan<A>,
    )
        requires
            answer matches Some(answer) ==> is_own.requires((answer,)) && one_judgement(is_own, answer),
            home_write_rule(answer, is_own, one),
            home_write_rule(answer, is_own, other),
        ensures
            one == other,
    {
    }
}
