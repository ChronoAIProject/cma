verus! {

pub open spec fn observed_position_rule(
    agent: &str, row_agent: &str, through: u64, sequence: u64, valid: bool,
) -> bool {
    valid == (row_agent@ == agent@
        && sequence as int - through as int == 1
        && sequence < 9_007_199_254_740_992u64)
}

pub open spec fn observed_source_rule(
    agent: &str, row_agent: &str, through: u64, sequence: u64, dated: bool, valid: bool,
) -> bool {
    valid == (dated && observed_position_rule(agent, row_agent, through, sequence, true))
}

pub open spec fn steering_successor_rule(
    fence: Option<(u64, &str)>, sequence: u64, stamp: &str, owner_message: bool, valid: bool,
) -> bool {
    let (position, recorded_stamp) = fence->Some_0;
    valid == ((fence is Some) ==> (owner_message
        && sequence as int - position as int == 1 && stamp@ == recorded_stamp@))
}

pub open spec fn generation_projection_rule(
    opened: u64, retired: u64, latest: Option<u64>, valid: bool,
) -> bool {
    valid == match latest {
        None => opened == 0 && retired == 0,
        Some(generation) => opened > 0 && opened != retired
            && generation <= 9_007_199_254_740_991u64
            && (generation == opened || generation == retired)
            && generation >= opened && generation >= retired,
    }
}

pub open spec fn next_native_open_rule(
    active: Option<u64>, previous: Option<u64>, generation: u64, valid: bool,
) -> bool {
    let lower_bound = match previous {
        None => 0,
        Some(value) => value,
    };
    valid == (active is None && lower_bound < generation)
}

pub open spec fn native_retirement_rule(
    active: Option<u64>, current: Option<u64>, previous: u64, generation: u64,
    result: NativeRetirement,
) -> bool {
    let advances = current == Some(previous) && active is None
        && generation as int - previous as int == 1;
    let ordered = (result is MissingIdentity) == (current is None)
        && (result is Refused) == (current is Some && !advances)
        && match result {
            NativeRetirement::Advance { generation: next } => advances && next == generation,
            _ => true,
        };
    ordered
}

pub open spec fn failed_turn_prewrite_rule(
    previous: Option<PrewriteEvidence>, turn: u64, source: u64, stamp: &str, result: Option<u64>,
) -> bool {
    let prior = previous->Some_0;
    let same_failure = previous is Some && turn as int - prior.operation as int == 1
        && source as int - prior.source as int == 1 && stamp@ == prior.stamp@;
    (result is Some) == same_failure && (result is Some ==> result->Some_0 == prior.source)
}

pub open spec fn pending_prewrite_position_rule(
    operation: u64, source: u64, head: u64, active: Option<u64>, valid: bool,
) -> bool {
    valid == (source == head && active is Some && active->Some_0 as int - operation as int == 1)
}

pub open spec fn pending_prewrite_source_rule(
    pending: Option<PrewriteEvidence>, dated: bool, head: u64, active: Option<u64>, valid: bool,
) -> bool {
    valid == (pending is Some ==> {
        let record = pending->Some_0;
        &&& active is Some
        &&& active->Some_0 as int - record.operation as int == 1
        &&& record.source == head
        &&& dated
    })
}

pub open spec fn response_turn_rule(
    active: Option<u64>, completed: Option<u64>, latest: Option<u64>, target: ResponseTurn,
) -> bool {
    let use_active = active is Some && latest == active;
    let use_completed = active is None && completed is Some && latest == completed;
    let exact = (target is Active) == use_active
        && (target is Completed) == use_completed
        && (target is None) == !(use_active || use_completed);
    exact
}

pub open spec fn response_evidence_rule(
    turn: u64, end: Option<u64>, event: ResponseEvidenceEvent, sequence: u64, stamp: &str,
    previous: Option<PrewriteEvidence>, effect: ResponseEvidenceEffect,
) -> bool {
    let approval = event is Approval && end is None;
    let usage = match event {
        ResponseEvidenceEvent::Usage { input, output } => Some((input, output)),
        ResponseEvidenceEvent::TurnUsage { turn: named, input, output } =>
            if named == Some(turn) { Some((input, output)) } else { None },
        _ => None,
    };
    let prewrite = match event {
        ResponseEvidenceEvent::PrewriteFailure(operation) =>
            end is None && turn as int - operation as int == 1,
        _ => false,
    };
    let failed = event == ResponseEvidenceEvent::TurnFailed(turn);
    match effect {
        ResponseEvidenceEffect::Unchanged => !approval && usage is None && !prewrite && !failed,
        ResponseEvidenceEffect::Approval { sequence: position } => approval && position == sequence,
        ResponseEvidenceEffect::Usage { turn: selected, sequence: position, input, output } =>
            usage == Some((input, output)) && selected == turn && position == sequence,
        ResponseEvidenceEffect::RememberPrewrite(record) => prewrite
            && event == ResponseEvidenceEvent::PrewriteFailure(record.operation)
            && record.source == sequence && record.stamp@ == stamp@,
        ResponseEvidenceEffect::AttachPrewrite(position) => failed
            && failed_turn_prewrite_rule(previous, turn, sequence, stamp, position),
    }
}

pub open spec fn projection_head_rule(view: ProjectionHead, valid: bool) -> bool {
    let exact_source = view.source_head == view.through && view.steering is None
        && view.source_active == view.active;
    let ordered_turn = match view.latest {
        None => view.active is None && view.completed is None && view.title is None,
        Some(latest) => 1 <= latest <= view.through
            && (view.active is Some ==> view.active == view.latest)
            && (view.active is None ==> view.completed == view.latest)
            && (view.title is Some ==> 1 <= view.title->Some_0 <= latest),
    };
    let task_status_covers = match view.task_status {
        None => view.through == 0,
        Some(position) => 1 <= position <= view.through
            && (view.latest is Some ==> view.latest->Some_0 <= position),
    };
    valid == (exact_source && ordered_turn && task_status_covers)
}

pub open spec fn projection_followups_rule(
    through: u64, active: Option<u64>, commands: Option<u64>, plan: Option<u64>,
    metadata: Option<u64>, valid: bool,
) -> bool {
    valid == ((commands is Some ==> 1 <= commands->Some_0 <= through)
        && (metadata is Some ==> 1 <= metadata->Some_0 <= through)
        && (plan is Some ==> (active is Some && active->Some_0 < plan->Some_0
            && 1 <= plan->Some_0 <= through)))
}

pub open spec fn completed_projection_rule(
    turn: u64, terminal: Option<u64>, latest: Option<u64>, active: Option<u64>, valid: bool,
) -> bool {
    valid == (terminal is Some && latest is Some && turn <= latest->Some_0
        && (active is Some ==> turn < active->Some_0))
}

pub open spec fn native_projection_rule(
    source_id: Option<&str>, source_generation: Option<u64>, logged: Option<(&str, u64)>,
    duplicate: bool, result: NativeProjection,
) -> bool {
    let complete = source_id is Some && source_generation is Some;
    let matches_published = complete && logged is Some
        && source_id->Some_0@ == logged->Some_0.0@ && source_generation->Some_0 == logged->Some_0.1;
    let first_open = complete && source_generation->Some_0 == 1 && logged is None
        && (exists |index: int| 0 <= index < source_id->Some_0@.len()
            && !(#[trigger] source_id->Some_0@[index]).is_whitespace());
    match result {
        NativeProjection::Confirmed => matches_published || (!complete && logged is None),
        NativeProjection::Duplicate => first_open && duplicate,
        NativeProjection::ValidateUnpublished => first_open && !duplicate,
        NativeProjection::Mismatch => !matches_published && (complete || logged is Some) && !first_open,
    }
}

}
