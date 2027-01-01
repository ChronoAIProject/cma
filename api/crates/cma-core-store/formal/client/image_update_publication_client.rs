use cma_core_store::sandbox_transactions::image_update_publication_rules::{
    agent_reopens, anchor_is_recorded, answer_is_complete, complete_answer_rule, continued_pause, every_agent_reopens,
    looks_for_continued_pause, one_late, suspended_is_original, suspended_original_rule, update_pauses, update_pauses_rule, update_reopens,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn only_a_proved_rollback_ends_paused<P: FnOnce() -> bool, F: FnOnce() -> bool>(own: P, foreign: F)
        requires
            own.requires(()), one_late(own), own.ensures((), true),
            foreign.requires(()), one_late(foreign), foreign.ensures((), false),
    {
        let unread = || -> (proved: bool) requires false, { true };
        let proved = update_pauses(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, own);
        let other = update_pauses(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, foreign);
        let running = update_pauses(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, unread);
        let pause = update_pauses(MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback, unread);
        assert(proved && !other && !running && !pause); // checks update_pauses_rule with image_update_publication_client::only_a_proved_rollback_ends_paused in image_update_publication::a_foreign_operation_publishes_no_update
    }

    pub fn only_the_original_stays_suspended<U: FnOnce() -> bool, C: FnOnce() -> bool>(held: (&str, &str), another: (&str, &str), same: U, changed: C)
        requires
            held.0@ != another.0@, held.1@ != another.1@, same.requires(()), one_late(same), same.ensures((), true),
            changed.requires(()), one_late(changed), changed.ensures((), false),
    {
        let unread = || -> (unchanged: bool) requires false, { true };
        let returned = suspended_is_original(held, held, 8, 8, unread);
        let kept = suspended_is_original(held, held, 6, 8, same);
        let late = suspended_is_original(held, held, 6, 8, changed);
        let runtime = suspended_is_original((another.0, held.1), held, 8, 8, unread);
        let image = suspended_is_original((held.0, another.1), held, 8, 8, unread);
        assert(returned && kept && !late && !runtime && !image); // checks suspended_original_rule with image_update_publication_client::only_the_original_stays_suspended in image_update_publication::only_the_original_runtime_stays_suspended
    }

    pub fn each_leg_reopens_in_its_own_phase() {
        let target = update_reopens(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, false);
        let original = update_reopens(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, true);
        let early = update_reopens(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, true);
        let late = update_reopens(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, false);
        let revive = update_reopens(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, false);
        assert(target && original && !early && !late && !revive); // checks update_reopens_rule with image_update_publication_client::each_leg_reopens_in_its_own_phase in image_update_publication::each_leg_reopens_in_its_own_phase
    }

    pub fn only_a_stale_holder_looks_for_a_pause() {
        let stale = looks_for_continued_pause(&Confirmed::StaleFence);
        let superseded = looks_for_continued_pause(&Confirmed::Superseded);
        assert(stale && !superseded); // checks continued_pause_sought_rule with image_update_publication_client::only_a_stale_holder_looks_for_a_pause in image_update_publication::a_continued_pause_confirms_its_update
    }

    pub fn a_continued_pause_confirms_its_update(row: u64) {
        let found = continued_pause(Some(row));
        let missing = continued_pause(None::<u64>);
        assert(found is Replayed && missing is StaleFence); // checks continued_pause_rule with image_update_publication_client::a_continued_pause_confirms_its_update in image_update_publication::a_continued_pause_confirms_its_update
    }

    pub fn only_parked_agents_of_the_sandbox_reopen(own: (&str, &str), another: (&str, &str))
        requires own.0@ != another.0@, own.1@ != another.1@,
    {
        let parked = agent_reopens(own, own, AgentStatus::Paused);
        let sandbox = agent_reopens((another.0, own.1), own, AgentStatus::Paused);
        let owner = agent_reopens((own.0, another.1), own, AgentStatus::Paused);
        let ready = agent_reopens(own, own, AgentStatus::Ready);
        assert(parked && !sandbox && !owner && !ready); // checks reopening_agent_rule with image_update_publication_client::only_parked_agents_of_the_sandbox_reopen in image_update_publication::only_parked_agents_of_the_sandbox_reopen
    }

    pub fn every_held_agent_is_compared(own: (&str, &str), another: (&str, &str))
        requires own.0@ != another.0@,
    {
        let parked = (own, AgentStatus::Paused);
        let foreign = (another, AgentStatus::Paused);
        let ready = (own, AgentStatus::Ready);
        let both: [((&str, &str), AgentStatus); 2] = [parked, parked];
        let last: [((&str, &str), AgentStatus); 2] = [parked, foreign];
        let first: [((&str, &str), AgentStatus); 2] = [ready, parked];
        let none: [((&str, &str), AgentStatus); 0] = [];
        let all = every_agent_reopens(&both, own);
        let refused_last = every_agent_reopens(&last, own);
        let refused_first = every_agent_reopens(&first, own);
        let empty = every_agent_reopens(&none, own);
        assert(both@[0] == parked && both@[1] == parked && last@[1] == foreign && first@[0] == ready);
        assert(all && !refused_last && !refused_first && empty); // checks every_agent_reopens_rule with image_update_publication_client::every_held_agent_is_compared in image_update_publication::only_parked_agents_of_the_sandbox_reopen
    }

    pub fn an_answer_covers_every_agent_and_deletion<U: FnOnce() -> bool, C: FnOnce() -> bool>(same: U, changed: C)
        requires
            same.requires(()), one_late(same), same.ensures((), true),
            changed.requires(()), one_late(changed), changed.ensures((), false),
    {
        let unread = || -> (same: bool) requires false, { true };
        let complete = answer_is_complete(2, 2, same);
        let deletions = answer_is_complete(2, 2, changed);
        let fewer = answer_is_complete(1, 2, unread);
        assert(complete && !deletions && !fewer); // checks complete_answer_rule with image_update_publication_client::an_answer_covers_every_agent_and_deletion in image_update_publication::an_answer_covers_every_agent_and_deletion
    }

    pub fn only_its_own_row_records_the_original() {
        let one = anchor_is_recorded(1);
        let none = anchor_is_recorded(0);
        let two = anchor_is_recorded(2);
        assert(one && !none && !two); // checks anchor_recorded_rule with image_update_publication_client::only_its_own_row_records_the_original in image_update_publication::only_its_own_row_records_the_original
    }

    /// The same inputs have one answer.
    proof fn update_pauses_has_one_answer<Call2: FnOnce() -> bool>(
        kind: MajorOpKind, phase: OpExecPhase, proved: Call2, one: bool, other: bool,
    )
        requires
            kind is UpdateSandboxImage && phase is FencingRollback ==> proved.requires(()) && one_late(proved),
            update_pauses_rule(kind, phase, proved, one),
            update_pauses_rule(kind, phase, proved, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn suspended_is_original_has_one_answer<Call4: FnOnce() -> bool>(
        suspended: (&str, &str), held: (&str, &str), generation: u64, leg: u64, unchanged: Call4, one: bool, other: bool,
    )
        requires
            suspended.0@ == held.0@ && suspended.1@ == held.1@ && generation != leg ==> unchanged.requires(()) && one_late(unchanged),
            suspended_original_rule(suspended, held, generation, leg, unchanged, one),
            suspended_original_rule(suspended, held, generation, leg, unchanged, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn answer_is_complete_has_one_answer<Call2: FnOnce() -> bool>(
        answered: usize, held: usize, same_deletions: Call2, one: bool, other: bool,
    )
        requires
            answered == held ==> same_deletions.requires(()) && one_late(same_deletions),
            complete_answer_rule(answered, held, same_deletions, one),
            complete_answer_rule(answered, held, same_deletions, other),
        ensures
            one == other,
    {
    }
}
