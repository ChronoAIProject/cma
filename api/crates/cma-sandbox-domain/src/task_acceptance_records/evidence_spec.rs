verus! {

pub open spec fn task_admission_rule<R>(request: TaskRequest<'_, R>, previous: Option<KeptTask<'_>>, admitted: bool) -> bool {
    admitted == match (request, previous) {
        (TaskRequest::Declare { .. }, None) => true,
        (TaskRequest::Declare { .. }, Some(task)) => task.standing is Succeeded,
        (TaskRequest::Retry { .. }, None) => false,
        (TaskRequest::Retry { task_id, after }, Some(task)) => {
            &&& task.task_id@ == task_id@
            &&& task.turn == after
            &&& task.standing is NeedsAttention || task.standing is Indeterminate
        },
    }
}

pub open spec fn bound_task_rule<I, R>(
    request: TaskRequest<'_, R>, command: &I, previous: Option<BoundTask<'_, I, R>>, bound: Option<BoundTask<'_, I, R>>,
) -> bool {
    match request {
        TaskRequest::Declare { requirements } => bound == Some(BoundTask { task_id: command, requirements }),
        TaskRequest::Retry { .. } => bound == previous,
    }
}

pub open spec fn execution_step_rule<G>(active: Option<u64>, own: u64, log: &AgentLogKind<G>, step: ExecutionStep<'_>) -> bool {
    match *log {
        AgentLogKind::PlanSet { entries } => if active == Some(own) {
            match step { ExecutionStep::Plan(kept) => kept@ == entries@, _ => false }
        } else {
            step is Nothing
        },
        AgentLogKind::ConversationGap { .. } => if active == Some(own) { step is Gap } else { step is Nothing },
        AgentLogKind::TurnCompleted { turn_sequence } =>
            step == (ExecutionStep::Conclude { turn: turn_sequence, failure: None }),
        AgentLogKind::TurnFailed { turn_sequence, .. } =>
            step == (ExecutionStep::Conclude { turn: turn_sequence, failure: Some(Reason::ExecutionFailed) }),
        AgentLogKind::TurnInterrupted { turn_sequence } =>
            step == (ExecutionStep::Conclude { turn: turn_sequence, failure: Some(Reason::Interrupted) }),
        _ => step is Nothing,
    }
}

pub open spec fn task_open_rule(own: u64, turn: u64, standing: Standing, open: bool) -> bool {
    open <==> own == turn && standing is InProgress
}

/// The entry at `found` is the only one with this title before `end`.
pub open spec fn only_entry(plan: Seq<AgentPlanStep>, title: Seq<char>, end: int, found: Option<usize>) -> bool {
    match found {
        Some(place) => {
            &&& 0 <= place < end
            &&& plan[place as int].title@ == title
            &&& forall|i: int| 0 <= i < end && (#[trigger] plan[i]).title@ == title ==> i == place
        },
        None => forall|i: int| 0 <= i < end ==> (#[trigger] plan[i]).title@ != title,
    }
}

/// The entry at `place` is completed and no other entry has its title.
pub open spec fn one_completed(plan: Seq<AgentPlanStep>, title: Seq<char>, place: int) -> bool {
    &&& 0 <= place < plan.len()
    &&& plan[place].title@ == title
    &&& plan[place].status@ == "completed"@
    &&& forall|i: int| 0 <= i < plan.len() && (#[trigger] plan[i]).title@ == title ==> i == place
}

pub open spec fn plan_completes(plan: Seq<AgentPlanStep>, title: Seq<char>) -> bool {
    exists|place: int| #[trigger] one_completed(plan, title, place)
}

pub open spec fn completed_step_rule<D>(evidence: Evidence<'_, D>, plan: Seq<AgentPlanStep>, done: bool) -> bool {
    match evidence {
        Evidence::PlanStep { title } => done == plan_completes(plan, title@),
        Evidence::Deliverable { .. } => !done,
    }
}

pub open spec fn item_missing<D>(item: Requirement<'_, D>, delivery: bool) -> bool {
    item.required && match item.evidence {
        Evidence::PlanStep { .. } => !delivery && !item.completed,
        Evidence::Deliverable { .. } => delivery && !item.delivered,
    }
}

pub open spec fn something_missing<D>(items: Seq<Requirement<'_, D>>, delivery: bool) -> bool {
    exists|i: int| 0 <= i < items.len() && item_missing(#[trigger] items[i], delivery)
}

pub open spec fn task_verdict_rule<D>(
    failure: Option<Reason>, incomplete: bool, items: Seq<Requirement<'_, D>>, verdict: Standing,
) -> bool {
    verdict == match failure {
        Some(reason) => Standing::NeedsAttention(reason),
        None => if incomplete {
            Standing::Indeterminate(Reason::HistoryIncomplete)
        } else if something_missing(items, false) {
            Standing::NeedsAttention(Reason::RequiredStepsIncomplete)
        } else if something_missing(items, true) {
            Standing::NeedsAttention(Reason::RequiredDeliverablesMissing)
        } else {
            Standing::Succeeded
        },
    }
}

pub open spec fn delivery_awaited(own: u64, turn: u64, standing: Standing) -> bool {
    own == turn && (standing == Standing::NeedsAttention(Reason::RequiredDeliverablesMissing)
        || standing == Standing::NeedsAttention(Reason::RequiredStepsIncomplete))
}

/// A required delivery of the resource that was read.
pub open spec fn same_delivery<D>(item: (Requirement<'_, D>, bool)) -> bool {
    item.0.required && item.0.evidence is Deliverable && item.1
}

pub open spec fn first_delivery<D>(items: Seq<(Requirement<'_, D>, bool)>, place: int) -> bool {
    &&& 0 <= place < items.len()
    &&& same_delivery(items[place])
    &&& forall|i: int| 0 <= i < place ==> !same_delivery(#[trigger] items[i])
}

pub open spec fn delivery_place_rule<D>(
    own: u64, turn: u64, standing: Standing, items: Seq<(Requirement<'_, D>, bool)>, place: Option<usize>,
) -> bool {
    match place {
        Some(place) => {
            &&& delivery_awaited(own, turn, standing)
            &&& first_delivery(items, place as int)
            &&& !items[place as int].0.delivered
        },
        None => delivery_awaited(own, turn, standing) ==>
            forall|i: int| #[trigger] first_delivery(items, i) ==> items[i].0.delivered,
    }
}

pub open spec fn same_receipt_rule(own: u64, turn: u64, kept: Receipt<'_>, read: Receipt<'_>, same: bool) -> bool {
    same <==> own == turn && kept.answer_id@ == read.answer_id@ && kept.delivery_id@ == read.delivery_id@
}

pub open spec fn unconfirmed_output_rule<D>(item: Requirement<'_, D>, output: Option<&D>) -> bool {
    output == match item.evidence {
        Evidence::Deliverable { resource } => if item.required && !item.delivered { Some(resource) } else { None },
        Evidence::PlanStep { .. } => None,
    }
}

} // verus!
