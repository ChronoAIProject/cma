use cma_core_store::{agent_control_receipt::rules::ControlSubject, agent_restart_predecessor::rules::{AcceptedRestart, LaterRuntime, RestartOrigin, StopEvidence}, agent_restart_work::rules::*};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

fn a_boot_id_is_lowercase(bytes: &[u8], other: &[u8], short: &[u8])
    requires
        bytes@.len() == 32, forall|i: int| 0 <= i < 32 ==> bytes@[i] == 97u8,
        other@.len() == 32, other@[5] == 65u8,
        short@.len() == 31,
{
    let exact = boot_id_valid(bytes);
    let upper = boot_id_valid(other);
    proof { assert(!boot_digit(other@[5])); }
    let cut = boot_id_valid(short);
    assert(exact && !upper && !cut); // checks boot_id_rule with restart_work_client::a_boot_id_is_lowercase in restart_work::numbered_open_keeps_its_original_identity_after_the_receiver_cutover
}

fn an_older_record_names_the_retained_runtime(id: &str, other: &str, boot: &str)
    requires id@ != other@, boot_id_rule(boot.spec_bytes(), true),
{
    let runtime = LaterRuntime { sandbox: id, generation: 3, home: id, boot };
    let exact = open_authority(2, Some(&runtime), id, Some(&runtime));
    let unknown = open_authority(2, Some(&runtime), id, None);
    let later = open_authority(2, Some(&runtime), id, Some(&LaterRuntime { generation: 4, ..runtime }));
    let moved = open_authority(2, Some(&runtime), id, Some(&LaterRuntime { home: other, ..runtime }));
    let foreign = open_authority(2, Some(&runtime), other, Some(&runtime));
    let extended = open_authority(3, Some(&runtime), id, Some(&runtime));
    let unread = open_authority(2, None, id, Some(&runtime));
    assert(exact is Current && unknown is Stale && later is Stale && moved is Stale && foreign is Invalid && extended is Invalid && unread is Invalid); // checks open_authority_rule with restart_work_client::an_older_record_names_the_retained_runtime in restart_work::numbered_open_keeps_its_original_identity_after_the_receiver_cutover
}

fn an_open_keeps_its_digest(id: &str, other: &str)
    requires id@ != other@,
{
    let exact = open_recorded(id, id, || -> (r: bool) ensures r { true });
    let changed = open_recorded(id, id, || -> (r: bool) ensures !r { false });
    let foreign = open_recorded(other, id, || -> (r: bool) ensures r { true });
    assert(exact && !changed && !foreign); // checks open_recorded_rule with restart_work_client::an_open_keeps_its_digest in restart_work::numbered_open_keeps_its_original_identity_after_the_receiver_cutover
}

fn an_open_continues_the_accepted_restart(id: &str, other: &str)
    requires id@ != other@,
{
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed: id, completed_at: Some(5) };
    let origin = RestartOrigin { conversation: id, trimmed: id, evidence, runtime: None };
    let accepted = AcceptedRestart { operation: id, agent: id, worktree: id, revision: 7, incarnation: 4, stop_operation: id, accepted_at: Some(9), origin: Some(origin) };
    let open = RecordedOpen { slot: id, operation: id, digest: id, incarnation: Some(4), resume: Some(id) };
    let exact = open_continues(id, &accepted, &open, || -> (r: bool) ensures r { true });
    let earlier = open_continues(id, &accepted, &RecordedOpen { incarnation: Some(3), ..open }, || -> (r: bool) ensures r { true });
    let fresh = open_continues(id, &accepted, &RecordedOpen { resume: None, ..open }, || -> (r: bool) ensures r { true });
    let moved = open_continues(id, &accepted, &RecordedOpen { resume: Some(other), ..open }, || -> (r: bool) ensures r { true });
    let sourceless = open_continues(id, &AcceptedRestart { origin: None, ..accepted }, &open, || -> (r: bool) ensures r { true });
    let changed = open_continues(id, &accepted, &open, || -> (r: bool) ensures !r { false });
    assert(exact && !earlier && !fresh && !moved && !sourceless && !changed); // checks open_continues_rule with restart_work_client::an_open_continues_the_accepted_restart in restart_work::a_recorded_open_is_the_only_unresolved_effect
}

fn a_close_receipt_touches_the_process(id: &str) {
    let other = LedgerEntry { effect: ProcessEffect::Other, operation: id, digest: id };
    let close = LedgerEntry { effect: ProcessEffect::Close, operation: id, digest: id };
    let quiet = [other, other];
    let closed = [other, close];
    let untouched = process_untouched(&quiet);
    let touched = process_untouched(&closed);
    proof { assert(closed@[1].effect is Close); }
    assert(untouched && !touched); // checks process_untouched_rule with restart_work_client::a_close_receipt_touches_the_process in restart_work::a_recorded_open_is_the_only_unresolved_effect
}

fn a_sent_restart_has_one_unresolved_open(id: &str, other: &str)
    requires id@ != other@,
{
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 3, completed: id, completed_at: Some(5) };
    let origin = RestartOrigin { conversation: id, trimmed: id, evidence, runtime: None };
    let accepted = AcceptedRestart { operation: id, agent: id, worktree: id, revision: 7, incarnation: 4, stop_operation: id, accepted_at: Some(9), origin: Some(origin) };
    let open = RecordedOpen { slot: id, operation: id, digest: id, incarnation: Some(4), resume: Some(id) };
    let entry = LedgerEntry { effect: ProcessEffect::Open, operation: id, digest: id };
    let one = [entry];
    let foreign = [LedgerEntry { operation: other, ..entry }];
    let changed = [LedgerEntry { digest: other, ..entry }];
    let none: [LedgerEntry<'_>; 0] = [];
    proof { assert(foreign@[0].operation@ == other@); assert(changed@[0].digest@ == other@); assert(one@[0].effect is Open); }
    let sent = restart_ledger(id, &accepted, Some(&open), &one, &none, || -> (r: bool) ensures r { true });
    let waiting = restart_ledger(id, &accepted, None, &none, &none, || -> (r: bool) ensures r { true });
    let unsent = restart_ledger(id, &accepted, None, &one, &none, || -> (r: bool) ensures r { true });
    let lost = restart_ledger(id, &accepted, Some(&open), &none, &none, || -> (r: bool) ensures r { true });
    let other_operation = restart_ledger(id, &accepted, Some(&open), &foreign, &none, || -> (r: bool) ensures r { true });
    let other_digest = restart_ledger(id, &accepted, Some(&open), &changed, &none, || -> (r: bool) ensures r { true });
    let received = restart_ledger(id, &accepted, Some(&open), &one, &one, || -> (r: bool) ensures r { true });
    assert(sent && waiting && !unsent && !lost && !other_operation && !other_digest && !received); // checks restart_ledger_rule with restart_work_client::a_sent_restart_has_one_unresolved_open in restart_work::a_recorded_open_is_the_only_unresolved_effect
}

fn a_requested_stop_ends_the_work(id: &str) {
    let running = restart_running(AgentStatus::Restarting, None);
    let stopping = restart_running(AgentStatus::Restarting, Some(id));
    let ready = restart_running(AgentStatus::Ready, None);
    assert(running && !stopping && !ready); // checks restart_running_rule with restart_work_client::a_requested_stop_ends_the_work in restart_work::a_teardown_belongs_to_its_restart
}

fn a_teardown_needs_a_restarting_agent() {
    let present = teardown_present(AgentStatus::Restarting, Some(5u64));
    let absent = teardown_present::<u64>(AgentStatus::Restarting, None);
    let stopped = teardown_present(AgentStatus::Stopped, Some(5u64));
    assert(present == Some(5u64) && absent is None && stopped is None); // checks teardown_present_rule with restart_work_client::a_teardown_needs_a_restarting_agent in restart_work::a_teardown_belongs_to_its_restart
}

fn a_teardown_is_asked_after_the_acceptance(id: &str, other: &str)
    requires id@ != other@, id@ != "owner"@,
{
    let accepted = AcceptedRestart { operation: id, agent: id, worktree: id, revision: 7, incarnation: 4, stop_operation: id, accepted_at: Some(9), origin: None };
    let subject = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let request = TeardownRequest { subject, status: AgentStatus::Restarting, expected: 7, revision: 8, reason: Some(id), restart: id };
    let exact = teardown_requested(&request, &subject, 8, Some(id), &accepted, || -> (r: bool) ensures r { true });
    let early = teardown_requested(&TeardownRequest { expected: 6, revision: 7, ..request }, &subject, 8, Some(id), &accepted, || -> (r: bool) ensures r { true });
    let skipped = teardown_requested(&TeardownRequest { revision: 9, ..request }, &subject, 9, Some(id), &accepted, || -> (r: bool) ensures r { true });
    let future = teardown_requested(&request, &subject, 7, Some(id), &accepted, || -> (r: bool) ensures r { true });
    let changed = teardown_requested(&request, &subject, 8, Some(other), &accepted, || -> (r: bool) ensures r { true });
    let foreign = teardown_requested(&TeardownRequest { restart: other, ..request }, &subject, 8, Some(id), &accepted, || -> (r: bool) ensures r { true });
    let consumed = teardown_requested(&request, &subject, 8, Some(id), &accepted, || -> (r: bool) ensures !r { false });
    let deleted = teardown_requested(&TeardownRequest { reason: None, ..request }, &subject, 8, Some("owner"), &accepted, || -> (r: bool) ensures r { true });
    let unowned = teardown_requested(&TeardownRequest { reason: None, ..request }, &subject, 8, Some(id), &accepted, || -> (r: bool) ensures r { true });
    assert(exact && !early && !skipped && !future && !changed && !foreign && !consumed && deleted && !unowned); // checks teardown_requested_rule with restart_work_client::a_teardown_is_asked_after_the_acceptance in restart_work::a_teardown_belongs_to_its_restart
}

/// The same inputs have one answer.
proof fn open_recorded_has_one_answer<F: FnOnce() -> bool>(
    slot: &str, agent: &str, intact: F, one: bool, other: bool,
)
    requires
        intact.requires(()),
        forall |yes: bool| !(#[trigger] intact.ensures((), yes) && intact.ensures((), !yes)),
        open_recorded_rule(slot, agent, intact, one),
        open_recorded_rule(slot, agent, intact, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn open_continues_has_one_answer<F: FnOnce() -> bool>(
    agent: &str, accepted: &AcceptedRestart<'_>, open: &RecordedOpen<'_>, intact: F, one: bool, other: bool,
)
    requires
        intact.requires(()),
        forall |yes: bool| !(#[trigger] intact.ensures((), yes) && intact.ensures((), !yes)),
        open_continues_rule(agent, accepted, open, intact, one),
        open_continues_rule(agent, accepted, open, intact, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn restart_ledger_has_one_answer<F: FnOnce() -> bool>(
    agent: &str, accepted: &AcceptedRestart<'_>, open: Option<&RecordedOpen<'_>>, debts: &[LedgerEntry<'_>], receipts: &[LedgerEntry<'_>], intact: F, one: bool, other: bool,
)
    requires
        intact.requires(()),
        forall |yes: bool| !(#[trigger] intact.ensures((), yes) && intact.ensures((), !yes)),
        restart_ledger_rule(agent, accepted, open, debts@, receipts@, intact, one),
        restart_ledger_rule(agent, accepted, open, debts@, receipts@, intact, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn teardown_requested_has_one_answer<F: FnOnce() -> bool>(
    request: &TeardownRequest<'_>, agent: &ControlSubject<'_>, revision: u64, reason: Option<&str>, accepted: &AcceptedRestart<'_>, same_predecessor: F, one: bool, other: bool,
)
    requires
        same_predecessor.requires(()),
        forall |yes: bool| !(#[trigger] same_predecessor.ensures((), yes) && same_predecessor.ensures((), !yes)),
        teardown_requested_rule(request, agent, revision, reason, accepted, same_predecessor, one),
        teardown_requested_rule(request, agent, revision, reason, accepted, same_predecessor, other),
    ensures
        one == other,
{
}

}
