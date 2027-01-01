use cma_sandbox_domain::agent_log_records::{AgentLogKind, AgentPlanStep};
use cma_sandbox_domain::task_acceptance_records::evidence::*;
use vstd::prelude::*;

verus! {

pub fn check_task_admission(name: &str, other: &str, asked: &[u8])
    requires name@ != other@,
{
    let kept = KeptTask { task_id: name, turn: 4, standing: Standing::Succeeded };
    let failed = KeptTask { standing: Standing::NeedsAttention(Reason::Interrupted), ..kept };
    let open = KeptTask { standing: Standing::InProgress, ..kept };
    let first = task_admitted(TaskRequest::Declare { requirements: asked }, None);
    let next = task_admitted(TaskRequest::Declare { requirements: asked }, Some(kept));
    let early = task_admitted(TaskRequest::Declare { requirements: asked }, Some(failed));
    let again = task_admitted::<u8>(TaskRequest::Retry { task_id: name, after: 4 }, Some(failed));
    let foreign = task_admitted::<u8>(TaskRequest::Retry { task_id: other, after: 4 }, Some(failed));
    let older = task_admitted::<u8>(TaskRequest::Retry { task_id: name, after: 3 }, Some(failed));
    let running = task_admitted::<u8>(TaskRequest::Retry { task_id: name, after: 4 }, Some(open));
    let ghost exact = first && next && !early && again && !foreign && !older && !running;
    assert(exact); // checks task_admission_rule with task_acceptance_client::check_task_admission in task_acceptance::a_retry_repeats_only_the_kept_task
}

pub fn check_bound_task<'a>(command: &'a u8, kept: BoundTask<'a, u8, u8>, asked: &'a [u8], name: &'a str) {
    let new = bound_task(TaskRequest::Declare { requirements: asked }, command, Some(kept));
    let again = bound_task(TaskRequest::Retry { task_id: name, after: 4 }, command, Some(kept));
    let none = bound_task::<u8, u8>(TaskRequest::Retry { task_id: name, after: 4 }, command, None);
    let ghost exact = new == Some(BoundTask { task_id: command, requirements: asked }) && again == Some(kept) && none is None;
    assert(exact); // checks bound_task_rule with task_acceptance_client::check_bound_task in task_acceptance::a_retry_keeps_the_task_and_its_requirements
}

pub fn check_execution_step(plan: &AgentLogKind<u8>)
    requires plan is PlanSet,
{
    let own = execution_step(Some(4), 4, plan);
    let other = execution_step(Some(5), 4, plan);
    let idle = execution_step(None, 4, plan);
    let gap = execution_step::<u8>(Some(4), 4, &AgentLogKind::ConversationGap { frames: 1 });
    let done = execution_step::<u8>(None, 4, &AgentLogKind::TurnCompleted { turn_sequence: 7 });
    let stopped = execution_step::<u8>(None, 4, &AgentLogKind::TurnInterrupted { turn_sequence: 7 });
    let ghost exact = own is Plan && other is Nothing && idle is Nothing && gap is Gap
        && done == (ExecutionStep::Conclude { turn: 7, failure: None })
        && stopped == (ExecutionStep::Conclude { turn: 7, failure: Some(Reason::Interrupted) });
    assert(exact); // checks execution_step_rule with task_acceptance_client::check_execution_step in task_acceptance::each_log_entry_has_its_step
}

pub fn check_task_open() {
    let own = is_open(4, 4, Standing::InProgress);
    let other = is_open(4, 5, Standing::InProgress);
    let done = is_open(4, 4, Standing::Succeeded);
    let ghost exact = own && !other && !done;
    assert(exact); // checks task_open_rule with task_acceptance_client::check_task_open in task_acceptance::only_a_task_in_progress_changes
}

pub fn check_completed_step(title: &str, once: &[AgentPlanStep], twice: &[AgentPlanStep])
    requires
        once@.len() == 1, once@[0].title@ == title@, once@[0].status@ == "completed"@,
        twice@.len() == 2, twice@[0].title@ == title@, twice@[1].title@ == title@,
{
    let done = step_is_completed::<u8>(Evidence::PlanStep { title }, once);
    let unclear = step_is_completed::<u8>(Evidence::PlanStep { title }, twice);
    let delivery = step_is_completed(Evidence::Deliverable { resource: &0u8 }, once);
    proof {
        assert(one_completed(once@, title@, 0));
        assert(plan_completes(once@, title@));
        assert forall|place: int| !#[trigger] one_completed(twice@, title@, place) by {
            assert(twice@[0].title@ == title@ && twice@[1].title@ == title@);
        }
        assert(!plan_completes(twice@, title@));
    }
    let ghost exact = done && !unclear && !delivery;
    assert(exact); // checks completed_step_rule with task_acceptance_client::check_completed_step in task_acceptance::a_step_needs_one_completed_entry
}

pub fn check_task_verdict(title: &str) {
    let step = Requirement { required: true, evidence: Evidence::PlanStep { title }, completed: false, delivered: true };
    let file = Requirement { required: true, evidence: Evidence::Deliverable { resource: &0u8 }, completed: true, delivered: false };
    let both = [file, step];
    let only = [file];
    let optional = [Requirement { required: false, ..file }];
    let failed = task_verdict(Some(Reason::Interrupted), true, &both);
    let unclear = task_verdict(None, true, &both);
    let steps = task_verdict(None, false, &both);
    let files = task_verdict(None, false, &only);
    let done = task_verdict(None, false, &optional);
    proof {
        assert(item_missing(both@[1], false));
        assert(item_missing(only@[0], true));
    }
    let ghost exact = failed == Standing::NeedsAttention(Reason::Interrupted)
        && unclear == Standing::Indeterminate(Reason::HistoryIncomplete)
        && steps == Standing::NeedsAttention(Reason::RequiredStepsIncomplete)
        && files == Standing::NeedsAttention(Reason::RequiredDeliverablesMissing) && done is Succeeded;
    assert(exact); // checks task_verdict_rule with task_acceptance_client::check_task_verdict in task_acceptance::a_verdict_names_the_first_thing_that_is_missing
}

pub fn check_delivery_place() {
    let missing = Standing::NeedsAttention(Reason::RequiredDeliverablesMissing);
    let open = Requirement { required: true, evidence: Evidence::Deliverable { resource: &0u8 }, completed: false, delivered: false };
    let kept = Requirement { delivered: true, ..open };
    let items = [(open, false), (open, true), (kept, true)];
    let full = [(kept, true), (open, true)];
    let second = delivery_place(4, 4, missing, &items);
    let taken = delivery_place(4, 4, missing, &full);
    let other = delivery_place(4, 5, missing, &items);
    let done = delivery_place(4, 4, Standing::Succeeded, &items);
    proof {
        assert(!same_delivery(items@[0]) && same_delivery(items@[1]));
        assert(first_delivery(items@, 1));
        assert(first_delivery(full@, 0));
    }
    let ghost exact = second == Some(1usize) && taken is None && other is None && done is None;
    assert(exact); // checks delivery_place_rule with task_acceptance_client::check_delivery_place in task_acceptance::a_delivery_goes_to_the_first_requirement_of_its_resource
}

pub fn check_same_receipt(answer: &str, delivery: &str)
    requires answer@ != delivery@,
{
    let kept = Receipt { answer_id: answer, delivery_id: delivery };
    let same = is_same_receipt(4, 4, kept, kept);
    let later = is_same_receipt(4, 5, kept, kept);
    let swapped = is_same_receipt(4, 4, kept, Receipt { answer_id: delivery, delivery_id: answer });
    let part = is_same_receipt(4, 4, kept, Receipt { delivery_id: answer, ..kept });
    let ghost exact = same && !later && !swapped && !part;
    assert(exact); // checks same_receipt_rule with task_acceptance_client::check_same_receipt in task_acceptance::a_receipt_confirms_only_its_own_delivery
}

pub fn check_unconfirmed_output(resource: &u8, title: &str) {
    let open = Requirement { required: true, evidence: Evidence::Deliverable { resource }, completed: false, delivered: false };
    let listed = unconfirmed_output(open);
    let kept = unconfirmed_output(Requirement { delivered: true, ..open });
    let optional = unconfirmed_output(Requirement { required: false, ..open });
    let step = unconfirmed_output(Requirement { evidence: Evidence::PlanStep { title }, ..open });
    let ghost exact = listed == Some(resource) && kept is None && optional is None && step is None;
    assert(exact); // checks unconfirmed_output_rule with task_acceptance_client::check_unconfirmed_output in task_acceptance::a_summary_lists_what_is_unconfirmed
}

} // verus!
