use cma_core_store::create_progress::rules::{
    agent_is_unpublished, answered_home_is_own, cold_progress_window, late_answer_is_kept, late_answer_result,
    prepared_child_fence, prepared_workspace_is_own, progress_next, publication_time, published_profile,
    release_route, rollback_window, settled_work, undispatched_step, ColdProgress, CreateWork, PreparedLease,
    ProgressNext, ProgressStep, PublishedProfile, StartingAgent, UndispatchedStep,
};
use cma_core_store::create_rollback::cold_receiver_rules::ReceiverRuntime;
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::OpExecPhase;
use cma_core_store::create_progress::rules::{answered_home_rule, answers_no, marker_present, published_profile_rule, undispatched_step_rule, unpublished_agent_rule};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn only_a_rollback_asks_what_was_sent() {
        let rollback = rollback_window(OpExecPhase::FencingRollback);
        let executing = rollback_window(OpExecPhase::Executing);
        assert((rollback matches Some(operator) && operator@ == "$gte"@) && executing is None); // checks rollback_window_rule with create_progress_client::only_a_rollback_asks_what_was_sent in create_progress::an_unanswered_send_counts_from_the_deadline
    }

    pub fn a_marker_needs_an_unbound_home(fault: u8) {
        let unread = || -> (home: Result<bool, u8>) requires false, { Ok(true) };
        let missing = undispatched_step(None, unread);
        let clear = undispatched_step(Some(false), unread);
        let unbound = undispatched_step(Some(true), || -> (home: Result<bool, u8>) ensures home == Ok::<bool, u8>(true), { Ok(true) });
        let bound = undispatched_step(Some(true), || -> (home: Result<bool, u8>) ensures home == Ok::<bool, u8>(false), { Ok(false) });
        let failed = undispatched_step(Some(true), || -> (home: Result<bool, u8>) ensures home == Err::<bool, u8>(fault), { Err(fault) });
        assert(missing == Ok::<_, u8>(UndispatchedStep::Refuse) && clear == Ok::<_, u8>(UndispatchedStep::Confirm) && unbound == Ok::<_, u8>(UndispatchedStep::ReadClaims) && bound == Ok::<_, u8>(UndispatchedStep::Refuse) && failed == Err::<UndispatchedStep, u8>(fault)); // checks undispatched_step_rule with create_progress_client::a_marker_needs_an_unbound_home in create_progress::a_marker_needs_an_unbound_home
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

    pub fn a_prepared_agent_is_untouched(held: bool) {
        let fresh = StartingAgent { status: AgentStatus::Starting, stop_requested: false, has_conversation: false, has_runtime_generation: false };
        let lease = || -> (own: bool) ensures own == held, { held };
        let own = agent_is_unpublished(fresh, lease);
        let ready = agent_is_unpublished(StartingAgent { status: AgentStatus::Ready, ..fresh }, lease);
        let stopped = agent_is_unpublished(StartingAgent { stop_requested: true, ..fresh }, lease);
        let spoken = agent_is_unpublished(StartingAgent { has_conversation: true, ..fresh }, lease);
        let started = agent_is_unpublished(StartingAgent { has_runtime_generation: true, ..fresh }, lease);
        assert(own == held && !ready && !stopped && !spoken && !started); // checks unpublished_agent_rule with create_progress_client::a_prepared_agent_is_untouched in create_progress::a_prepared_agent_is_untouched
    }

    pub fn only_the_same_profile_is_read(recorded: &str, content: String, fault: u8) {
        let ghost matches_content = recorded@ == content@;
        let unread = || -> (digest: Result<String, u8>) requires false, { Err(0) };
        let equal = |a: u64, b: u64| -> (same: bool) ensures same == (a == b), { a == b };
        let same = published_profile(7u64, 7u64, equal, recorded, unread);
        let failed = published_profile(7u64, 8u64, equal, recorded, || -> (digest: Result<String, u8>) ensures digest == Err::<String, u8>(fault), { Err(fault) });
        let ghost text = content@;
        let other = published_profile(7u64, 8u64, equal, recorded, move || -> (digest: Result<String, u8>) ensures digest matches Ok(value) && value@ == text, { Ok(content) });
        assert(same == Ok::<_, u8>(PublishedProfile::Same) && failed == Err::<PublishedProfile, u8>(fault) && other == Ok::<_, u8>(if matches_content { PublishedProfile::Changed } else { PublishedProfile::Corrupt })); // checks published_profile_rule with create_progress_client::only_the_same_profile_is_read in create_progress::only_the_same_profile_is_read
    }

    pub fn an_answer_names_the_stored_home(accepted: bool, answered: u64, home: u64) {
        let own = answered_home_is_own(accepted, answered, home, |a: u64, b: u64| -> (same: bool) ensures same == (a == b), { a == b });
        assert(own == (accepted && answered == home)); // checks answered_home_rule with create_progress_client::an_answer_names_the_stored_home in create_progress::an_answer_names_the_stored_home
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

    proof fn undispatched_step_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(
        has_marker: Option<bool>, home_is_unbound: F,
        one: Result<UndispatchedStep, E>, other: Result<UndispatchedStep, E>,
    )
        requires
            marker_present(has_marker) ==> cma_core_store::rules::answers_one_result(home_is_unbound),
            undispatched_step_rule(has_marker, home_is_unbound, one),
            undispatched_step_rule(has_marker, home_is_unbound, other),
        ensures
            one == other,
    {
    }

    proof fn agent_is_unpublished_has_one_answer<F: FnOnce() -> bool>(
        agent: StartingAgent, holds_lease: F,
        one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result(holds_lease),
            unpublished_agent_rule(agent, holds_lease, one),
            unpublished_agent_rule(agent, holds_lease, other),
        ensures
            one == other,
    {
    }

    proof fn published_profile_has_one_answer<T, E, S: FnOnce(T, T) -> bool, F: FnOnce() -> Result<String, E>>(
        stored: T, expected: T, same: S, recorded_digest: &str, content_digest: F,
        one: Result<PublishedProfile, E>, other: Result<PublishedProfile, E>,
    )
        requires
            cma_core_store::rules::answers_one_result_for(same, stored, expected),
            answers_no(same, stored, expected) ==> cma_core_store::rules::answers_one_result_text(content_digest),
            published_profile_rule(stored, expected, same, recorded_digest, content_digest, one),
            published_profile_rule(stored, expected, same, recorded_digest, content_digest, other),
        ensures
            one == other,
    {
    }

    proof fn answered_home_is_own_has_one_answer<H, S: FnOnce(H, H) -> bool>(
        accepted: bool, answered: H, home: H, same: S,
        one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result_for(same, answered, home),
            answered_home_rule(accepted, answered, home, same, one),
            answered_home_rule(accepted, answered, home, same, other),
        ensures
            one == other,
    {
    }
}
