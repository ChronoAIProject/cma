use crate::observed_owner::owner_coordinates_match;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn manager_record_path_rule(scope: ManagerScope<'_>, path: ManagerRecordPath<'_>) -> bool {
    let accepted = scope matches ManagerScope::Agent(agent) && 1 <= agent.spec_bytes().len() <= 128;
    &&& (path is HashAgent) <==> accepted
    &&& path matches ManagerRecordPath::HashAgent(agent) ==> scope matches ManagerScope::Agent(expected) && agent@ == expected@
    &&& path matches ManagerRecordPath::Literal(name) ==> (scope is Sandbox && name@ == "sandbox.json"@)
    &&& (path is Refuse) <==> (scope is Agent && !accepted)
}

pub open spec fn manager_gate_full_rule(resident: usize, full: bool) -> bool {
    full <==> resident >= 4096
}

pub open spec fn manager_inspect_gate_rule(handles: usize, inspect: bool) -> bool {
    inspect <==> handles <= 1
}

pub open spec fn manager_challenge_limit_rule(pending: usize, allow: bool) -> bool {
    allow <==> pending < 16
}

pub open spec fn manager_live_deadline_rule(remaining: Option<u128>, live: bool) -> bool {
    live <==> (remaining matches Some(nanos) && nanos > 0)
}

pub open spec fn manager_refresh_rule(current: Option<ObservedOwner<'_>>, wanted: ObservedOwner<'_>, required: bool, retired: bool, deadline_retained: bool, refresh: bool) -> bool {
    refresh <==> (required && !retired && deadline_retained
        && (current matches Some(owner) && owner_coordinates_match(owner, wanted)))
}

pub open spec fn manager_challenge_rule(observed: ObservedOwner<'_>, wanted: ObservedOwner<'_>, time: Option<Option<u128>>, action: ManagerChallenge) -> bool {
    let exact = owner_coordinates_match(observed, wanted);
    &&& (action is ReadClock) <==> (exact && time is None)
    &&& (action is Confirm) <==> (exact && (time matches Some(Some(nanos)) && nanos > 0))
}

pub open spec fn manager_confirm_revision_rule(before: u64, current: Option<ObservedOwner<'_>>, wanted: ObservedOwner<'_>, required: bool, revision: Option<u64>) -> bool {
    let increment = !(required && (current matches Some(owner) && owner_coordinates_match(owner, wanted)));
    &&& (revision is None) <==> (increment && before == u64::MAX)
    &&& revision matches Some(after) ==> after as int == before as int + (if increment { 1int } else { 0int })
}

pub open spec fn manager_confirm_record_rule<T>(owner: T, revision: u64, record: ManagerRecord<T>) -> bool {
    &&& record.owner == owner
    &&& record.required
    &&& !record.retired
    &&& record.revision == revision
}

pub open spec fn manager_revoke_record_rule<T>(owner: T, before: u64, record: Option<ManagerRecord<T>>) -> bool {
    &&& (record is None) <==> before == u64::MAX
    &&& record matches Some(next) ==> {
        &&& next.owner == owner
        &&& next.required
        &&& next.retired
        &&& next.revision as int == before as int + 1
    }
}

pub open spec fn manager_persist_confirmation_rule(refresh: bool, save: bool) -> bool {
    save <==> !refresh
}

pub open spec fn manager_publish_failure_rule<T, E>(next: T, observed: Result<(), E>, actions: Result<(), (E, [ManagerPublicationEffect<T>; 4])>) -> bool {
    &&& (actions is Ok) <==> observed is Ok
    &&& actions matches Err((error, plan)) ==> {
        &&& observed == Err(error)
        &&& plan@[0] == ManagerPublicationEffect::RetainRecord(next)
        &&& plan@[1] is ClearDeadline
        &&& plan@[2] is ClearChallenges
        &&& plan@[3] is Notify
    }
}

pub open spec fn manager_watermark_rule<T>(owner: ManagerWatermarkInput<T>, retired: bool, watermark: ManagerWatermark<T>) -> bool {
    &&& (watermark is Absent) <==> owner is Empty
    &&& (watermark is Refuse) <==> owner is Agent
    &&& watermark matches ManagerWatermark::Present(record, closed) ==> owner == ManagerWatermarkInput::Sandbox(record) && closed == retired
}

pub open spec fn manager_session_agent_rule(requested: &str, token: Option<&str>, allow: bool) -> bool {
    allow <==> (token is None || (token matches Some(agent) && agent@ == requested@))
}

pub open spec fn manager_scope_rule(scope: ManagerScope<'_>, owner: ObservedOwner<'_>, matches_scope: bool) -> bool {
    matches_scope <==> (
        (scope matches ManagerScope::Agent(id) && (owner.identity matches OwnerIdentity::Agent { agent } && id@ == agent@))
        || (scope matches ManagerScope::Sandbox(id) && (owner.identity matches OwnerIdentity::Sandbox { sandbox, .. } && id@ == sandbox@))
    )
}

pub open spec fn manager_deadline_source_rule(refresh: bool, prior: Option<u128>, deadline: ManagerDeadline) -> bool {
    (deadline is Prior) <==> (refresh && (prior matches Some(delta) && delta > 0))
}

}
