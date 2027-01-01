use cma_core_store::{agent_control_receipt::rules::{ControlKind, ControlSubject}, agent_control_transaction::rules::*};
use cma_sandbox_domain::{lease::{lease_renews_rule, ActiveOpLease, MajorOpKind}, status::AgentStatus};
use vstd::prelude::*;

verus! {

fn only_a_stop_or_delete_under_way_holds_an_operation() {
    let stop = held_operation(ControlKind::Stop, AgentStatus::Stopping);
    let deleting = held_operation(ControlKind::Delete, AgentStatus::Deleting);
    let deleted = held_operation(ControlKind::Delete, AgentStatus::Deleted);
    let stopped = held_operation(ControlKind::Stop, AgentStatus::Stopped);
    let other = held_operation(ControlKind::Delete, AgentStatus::Stopping);
    assert(stop == Some(MajorOpKind::StopAgent) && deleting == Some(MajorOpKind::DeleteAgent) && deleted == Some(MajorOpKind::DeleteAgent) && stopped is None && other is None); // checks held_operation_rule with control_transaction_client::only_a_stop_or_delete_under_way_holds_an_operation in control_transaction::only_a_stop_or_delete_under_way_holds_an_operation
}

fn each_operation_has_its_own_end() {
    let stop = operation_over(MajorOpKind::StopAgent, AgentStatus::Stopped);
    let delete = operation_over(MajorOpKind::DeleteAgent, AgentStatus::Deleted);
    let early = operation_over(MajorOpKind::DeleteAgent, AgentStatus::Stopped);
    let running = operation_over(MajorOpKind::StopAgent, AgentStatus::Stopping);
    let restart = operation_over(MajorOpKind::RestartAgent, AgentStatus::Stopped);
    assert(stop && delete && !early && !running && !restart); // checks operation_over_rule with control_transaction_client::each_operation_has_its_own_end in control_transaction::only_a_stop_or_delete_under_way_holds_an_operation
}

fn a_held_operation_names_its_first_receipt(id: &str, other: &str)
    requires id@ != other@,
{
    let control = ScheduledControl { kind: ControlKind::Stop, operation: id, target_revision: 4 };
    let last = ScheduledControl { kind: ControlKind::Stop, operation: id, target_revision: u64::MAX };
    let stopping = AgentState { status: AgentStatus::Stopping, revision: 5 };
    let earlier = AgentState { status: AgentStatus::Stopping, revision: 4 };
    let stop = MajorOpKind::StopAgent;
    let held = held_receipt(stop, &control, Some((id, stop)), (stopping, stopping));
    let missing = held_receipt(stop, &control, None, (stopping, stopping));
    let foreign = held_receipt(stop, &control, Some((other, stop)), (stopping, stopping));
    let kind = held_receipt(stop, &control, Some((id, MajorOpKind::DeleteAgent)), (stopping, stopping));
    let old = held_receipt(stop, &control, Some((id, stop)), (earlier, stopping));
    let end = held_receipt(stop, &last, Some((id, stop)), (stopping, stopping));
    assert(held == Some(5u64) && missing is None && foreign is None && kind is None && old is None && end is None); // checks held_receipt_rule with control_transaction_client::a_held_operation_names_its_first_receipt in control_transaction::a_scheduled_stop_needs_its_operation_and_receipt
}

fn a_held_operation_is_kept_until_it_is_over() {
    let stop = MajorOpKind::StopAgent;
    let delete = MajorOpKind::DeleteAgent;
    let running = held_outcome(stop, AgentStatus::Stopping, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true });
    let changed = held_outcome(stop, AgentStatus::Stopping, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false });
    let over = held_outcome(stop, AgentStatus::Stopped, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures !r { false });
    let settled = held_outcome(delete, AgentStatus::Deleted, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false });
    let unsettled = held_outcome(delete, AgentStatus::Deleted, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true });
    assert(running && !changed && over && settled && !unsettled); // checks held_outcome_rule with control_transaction_client::a_held_operation_is_kept_until_it_is_over in control_transaction::a_deleted_agent_needs_its_settled_delete
}

fn any_other_control_follows_its_workflow() {
    let same = workflow_outcome(5, 5, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false });
    let further = workflow_outcome(6, 5, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true });
    let left = workflow_outcome(6, 5, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures !r { false });
    let earlier = workflow_outcome(4, 5, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    assert(same && further && !left && !earlier); // checks workflow_outcome_rule with control_transaction_client::any_other_control_follows_its_workflow in control_transaction::every_other_control_needs_its_workflow
}

fn another_agent_never_answers_for_this_one(id: &str, other: &str)
    requires id@ != other@,
{
    let subject = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let (one, two) = (1u8, 2u8);
    let agent = Incarnation { subject, creation_key: id, creation_fingerprint: id, created_at: id, profile: &one, origin: &one };
    let same = same_incarnation(agent, agent, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r }, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r });
    let foreign = Incarnation { subject: ControlSubject { agent: other, ..subject }, ..agent };
    let foreign = same_incarnation(foreign, agent, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r }, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r });
    let created = Incarnation { created_at: other, ..agent };
    let created = same_incarnation(created, agent, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r }, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r });
    let origin = Incarnation { origin: &two, ..agent };
    let origin = same_incarnation(origin, agent, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r }, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r });
    assert(same && !foreign && !created && !origin); // checks incarnation_rule with control_transaction_client::another_agent_never_answers_for_this_one in control_transaction::another_agent_never_answers_for_this_one
}

fn a_renewed_lease_is_the_only_accepted_change(held: &ActiveOpLease, renewed: &ActiveOpLease, other: &ActiveOpLease)
    requires lease_renews_rule(held, renewed, true), lease_renews_rule(held, other, false), lease_renews_rule(other, renewed, false),
{
    let kept = renewed_agent(Some(renewed), held, None, || -> (r: bool) ensures r { true });
    let both = renewed_agent(Some(renewed), held, Some(held), || -> (r: bool) ensures r { true });
    let changed = renewed_agent(Some(renewed), held, Some(held), || -> (r: bool) ensures !r { false });
    let foreign = renewed_agent(Some(other), held, None, || -> (r: bool) ensures r { true });
    let unexpected = renewed_agent(Some(renewed), held, Some(other), || -> (r: bool) ensures r { true });
    let settled = renewed_agent(None, held, None, || -> (r: bool) ensures r { true });
    assert(kept && both && !changed && !foreign && !unexpected && !settled); // checks renewed_agent_rule with control_transaction_client::a_renewed_lease_is_the_only_accepted_change in control_transaction::a_renewed_lease_is_the_only_accepted_change
}

fn a_missing_origin_is_asked_for_as_missing() {
    let stored = origin_guard(Some(9u64));
    let missing = origin_guard::<u64>(None);
    assert(stored == OriginGuard::Equal(9u64) && missing == OriginGuard::<u64>::Absent); // checks origin_guard_rule with control_transaction_client::a_missing_origin_is_asked_for_as_missing in control_transaction::a_write_names_every_field_of_its_lease
}

fn the_next_fence_fits_its_column() {
    let first = next_control_fence(8);
    let last = next_control_fence(9_223_372_036_854_775_806);
    let full = next_control_fence(9_223_372_036_854_775_807);
    let above = next_control_fence(u64::MAX);
    assert(first == Some(9u64) && last == Some(9_223_372_036_854_775_807u64) && full is None && above is None); // checks control_fence_rule with control_transaction_client::the_next_fence_fits_its_column in control_transaction::the_next_fence_fits_its_column
}

fn a_reservation_belongs_to_the_ended_operation() {
    let started = reservation_of(MajorOpKind::StartAgent, Some(1u64), Some(2u64), Some(3u64));
    let open = reservation_of(MajorOpKind::RestartAgent, Some(1u64), Some(2u64), Some(3u64));
    let finished = reservation_of(MajorOpKind::RestartAgent, Some(1u64), None, Some(3u64));
    let unreserved = reservation_of(MajorOpKind::RestartAgent, Some(1u64), None, None);
    let stopped = reservation_of(MajorOpKind::StopAgent, Some(1u64), Some(2u64), Some(3u64));
    assert(started == Some(1u64) && open == Some(2u64) && finished == Some(3u64) && unreserved is None && stopped is None); // checks control_reservation_rule with control_transaction_client::a_reservation_belongs_to_the_ended_operation in restart_admission::a_successor_goes_above_the_fence_that_was_reserved_for_it
}

fn a_successor_goes_above_its_reservation(own: &str, other: &str)
    requires own@ != other@,
{
    let above = reserved_successor(StoredReservation::Named { operation: Some(own), fence: Some(30) }, own, 20, 25);
    let below = reserved_successor(StoredReservation::Named { operation: Some(own), fence: Some(10) }, own, 20, 25);
    let foreign = reserved_successor(StoredReservation::Named { operation: Some(other), fence: Some(30) }, own, 20, 25);
    let unnamed = reserved_successor(StoredReservation::Named { operation: None, fence: Some(30) }, own, 20, 25);
    let unfenced = reserved_successor(StoredReservation::Named { operation: Some(own), fence: None }, own, 20, 25);
    let zero = reserved_successor(StoredReservation::Named { operation: Some(own), fence: Some(0) }, own, 20, 25);
    let absent = reserved_successor(StoredReservation::Absent, own, 20, 25);
    let unreadable = reserved_successor(StoredReservation::Unreadable, own, 20, 25);
    let ghost raised = above == Some(31u64) && below == Some(21u64);
    let ghost kept = foreign == Some(25u64) && unnamed == Some(25u64) && absent == Some(25u64);
    assert(raised && kept && unfenced is None && zero is None && unreadable is None); // checks reserved_successor_rule with control_transaction_client::a_successor_goes_above_its_reservation in restart_admission::a_reservation_is_read_by_its_own_types
}

fn a_retry_ends_the_same_proved_log(one: &u8, two: &u8)
    requires *one != *two,
{
    let same = proved_tail_kept(Some(Some(one)), Some(one), |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r });
    let other = proved_tail_kept(Some(Some(one)), Some(two), |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r });
    let empty = proved_tail_kept(Some(None), None, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r });
    let grown = proved_tail_kept(Some(Some(one)), None, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r });
    let lost = proved_tail_kept(Some(None), Some(one), |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r });
    let unproved = proved_tail_kept(None, None, |l: &u8, r: &u8| -> (b: bool) ensures b == (*l == *r) { *l == *r });
    assert(same && !other && empty && !grown && !lost && !unproved); // checks proved_tail_rule with control_transaction_client::a_retry_ends_the_same_proved_log in control_transaction::a_retry_ends_the_same_proved_log
}

fn a_control_needs_its_receipt_its_agent_and_its_outcome() {
    let all = control_kept(Some(5), |n: u64| -> (r: bool) ensures r == (n == 5) { n == 5 }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let receipt = control_kept(Some(6), |n: u64| -> (r: bool) ensures r == (n == 5) { n == 5 }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let agent = control_kept(Some(5), |n: u64| -> (r: bool) ensures r == (n == 5) { n == 5 }, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true });
    let outcome = control_kept(Some(5), |n: u64| -> (r: bool) ensures r == (n == 5) { n == 5 }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false });
    let none = control_kept(None, |n: u64| -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    assert(all && !receipt && !agent && !outcome && !none); // checks control_kept_rule with control_transaction_client::a_control_needs_its_receipt_its_agent_and_its_outcome in control_transaction::every_other_control_needs_its_workflow
}

/// The same inputs have one answer.
proof fn held_outcome_has_one_answer<D: FnOnce() -> bool, E: FnOnce() -> bool>(
    held: MajorOpKind, status: AgentStatus, settled: D, unchanged: E, one: bool, other: bool,
)
    requires
        settled.requires(()), unchanged.requires(()),
        forall |yes: bool| !(#[trigger] settled.ensures((), yes) && settled.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] unchanged.ensures((), yes) && unchanged.ensures((), !yes)),
        held_outcome_rule(held, status, settled, unchanged, one),
        held_outcome_rule(held, status, settled, unchanged, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn workflow_outcome_has_one_answer<E: FnOnce() -> bool, C: FnOnce() -> bool>(
    current: u64, scheduled: u64, unchanged: E, continues: C, one: bool, other: bool,
)
    requires
        unchanged.requires(()), continues.requires(()),
        forall |yes: bool| !(#[trigger] unchanged.ensures((), yes) && unchanged.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] continues.ensures((), yes) && continues.ensures((), !yes)),
        workflow_outcome_rule(current, scheduled, unchanged, continues, one),
        workflow_outcome_rule(current, scheduled, unchanged, continues, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn control_kept_has_one_answer<R: FnOnce(u64) -> bool, S: FnOnce() -> bool, O: FnOnce() -> bool>(
    revision: Option<u64>, recorded: R, same: S, outcome: O, one: bool, other: bool,
)
    requires
        same.requires(()), outcome.requires(()),
        forall |revision: u64| recorded.requires((revision,)),
        forall |revision: u64, yes: bool| !(#[trigger] recorded.ensures((revision,), yes) && recorded.ensures((revision,), !yes)),
        forall |yes: bool| !(#[trigger] same.ensures((), yes) && same.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] outcome.ensures((), yes) && outcome.ensures((), !yes)),
        control_kept_rule(revision, recorded, same, outcome, one),
        control_kept_rule(revision, recorded, same, outcome, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn same_incarnation_has_one_answer<'a, P, O, F: FnOnce(&'a P, &'a P) -> bool, G: FnOnce(&'a O, &'a O) -> bool>(
    current: Incarnation<'a, P, O>, expected: Incarnation<'a, P, O>, same_profile: F, same_origin: G, one: bool, other: bool,
)
    requires
        same_profile.requires((current.profile, expected.profile)),
        same_origin.requires((current.origin, expected.origin)),
        forall |yes: bool| !(#[trigger] same_profile.ensures((current.profile, expected.profile), yes) && same_profile.ensures((current.profile, expected.profile), !yes)),
        forall |yes: bool| !(#[trigger] same_origin.ensures((current.origin, expected.origin), yes) && same_origin.ensures((current.origin, expected.origin), !yes)),
        incarnation_rule(current, expected, same_profile, same_origin, one),
        incarnation_rule(current, expected, same_profile, same_origin, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn renewed_agent_has_one_answer<E: FnOnce() -> bool>(
    stored: Option<&ActiveOpLease>, lease: &ActiveOpLease, expected: Option<&ActiveOpLease>, otherwise_equal: E, one: bool, other: bool,
)
    requires
        otherwise_equal.requires(()),
        forall |yes: bool| !(#[trigger] otherwise_equal.ensures((), yes) && otherwise_equal.ensures((), !yes)),
        renewed_agent_rule(stored, lease, expected, otherwise_equal, one),
        renewed_agent_rule(stored, lease, expected, otherwise_equal, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn proved_tail_kept_has_one_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    proved: Option<Option<&'a T>>, observed: Option<&'a T>, same: F, one: bool, other: bool,
)
    requires
        forall |left: &'a T, right: &'a T| same.requires((left, right)),
        forall |left: &'a T, right: &'a T, yes: bool| !(#[trigger] same.ensures((left, right), yes) && same.ensures((left, right), !yes)),
        proved_tail_rule(proved, observed, same, one),
        proved_tail_rule(proved, observed, same, other),
    ensures
        one == other,
{
}

}
