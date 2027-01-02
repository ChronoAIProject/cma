verus! {

pub open spec fn native_open_effects_rule(
    thread: Option<&str>,
    process_alive: bool,
    closed: bool,
    result: &NativeOpenEffects<'_>,
) -> bool {
    &&& result.remove_thread == thread
    &&& result.alive <==> process_alive && !closed
}

pub open spec fn keep_open_record_rule(stored: &str, removed: &str, result: bool) -> bool {
    result <==> stored@ != removed@
}

pub open spec fn native_open_count_rule(previous: usize, result: usize) -> bool {
    if previous == usize::MAX { result == previous } else { result as int == previous as int + 1 }
}

pub open spec fn session_load_plan_rule(kind: OpenKind, startup_verify: Option<bool>, result: &SessionLoadPlan) -> bool {
    &&& result.fetch_models <==> startup_verify != Some(true)
    &&& result.defer_metadata <==> startup_verify != Some(true)
    &&& result.publish_history <==> kind is Load
}

pub open spec fn opened_thread_rule<T>(history: Option<T>, resumed: Option<T>, result: Option<T>) -> bool {
    &&& history is Some ==> result == history
    &&& history is None ==> result == resumed
}

pub open spec fn configured_provider_rule(raw: Option<&str>, result: Option<&str>) -> bool {
    &&& result is Some <==> (raw matches Some(name) && name@.len() > 0)
    &&& result matches Some(name) ==> raw == Some(name)
}

pub open spec fn session_title_rule(raw: Option<&str>, result: bool) -> bool {
    result <==> (raw matches Some(title) && title@.len() > 0 && title@ != "New Agent"@)
}

pub open spec fn open_slot_rule(queued: usize, capacity: usize, result: Option<usize>) -> bool {
    &&& result is None <==> queued >= capacity
    &&& result matches Some(next) ==> next as int == queued as int + 1 && next <= capacity
}

pub open spec fn release_slot_rule(queued: usize, result: usize) -> bool {
    result as int == if queued == 0 { 0 } else { queued as int - 1 }
}

pub open spec fn generation_target_rule(kind: OpenKind, session: Option<&str>, result: Option<&str>) -> bool {
    &&& kind is New ==> result is None
    &&& !(kind is New) ==> result == session
}

pub open spec fn carry_record_rule(binding: Option<&str>, previous: &str, result: bool) -> bool {
    result <==> (binding matches Some(digest) && digest@ == previous@)
}

pub open spec fn native_work_blocks_rule(in_flight: usize, result: bool) -> bool {
    result <==> in_flight != 0
}

pub open spec fn inventory_required_rule(kind: OpenKind, carried_live: bool, result: bool) -> bool {
    !result <==> (kind is New || carried_live)
}

pub open spec fn inventory_empty_rule(thread_count: Option<usize>, cursor_empty: bool, result: bool) -> bool {
    result <==> thread_count == Some(0) && cursor_empty
}

pub open spec fn native_result_rule(
    requested: Option<&str>, returned: Option<&str>, expected_cwd: Option<&str>,
    returned_cwd: Option<&str>, result: &NativeOpenResult<'_>,
) -> bool {
    &&& requested is Some ==> result.session == requested
    &&& requested is None ==> result.session == returned
    &&& result.complete <==> (
        returned is Some && (expected_cwd matches Some(expected)
            && (returned_cwd matches Some(actual) && expected@ == actual@))
    )
}

pub open spec fn install_target_rule(requested: Option<&str>, installed: &str, result: bool) -> bool {
    !result <==> (requested matches Some(other) && other@ != installed@)
}

pub open spec fn close_open_rule(
    current: Option<&str>, retiring: &str, closed_count: usize, capacity: usize, result: &CloseOpenPlan,
) -> bool {
    &&& result.remember_closed_id <==> closed_count < capacity
    &&& !result.invalidate <==> closed_count < capacity
        && !(current matches Some(target) && target@ == retiring@)
}

pub open spec fn publish_open_rule(
    opened: &CompletedOpen<'_>, observed: &OpenSessionObservation<'_>,
    process_alive: bool, dead: bool, result: Option<&str>,
) -> bool {
    let same_session = opened.session matches Some(requested) && requested@ == observed.id@
        && (opened.native_session matches Some(reported) && reported@ == observed.id@);
    let live_revision = observed.exists && !(observed.closing || observed.closed_during_open)
        && opened.installed_instance == Some(observed.version.instance)
        && (opened.requested_generation matches Some(requested) ==> requested == observed.version.generation);
    let workspace_matches = observed.cwd matches Some(actual) && actual@ == opened.binding_cwd@;
    let completed_once = opened.native_complete && opened.native_calls == 1 && opened.installs == 1;
    &&& result is Some <==> same_session && live_revision && workspace_matches && completed_once
        && opened.eligible && !opened.invalid && process_alive && !dead
    &&& result matches Some(workspace) ==> (
        (opened.carried_cwd is None ==> workspace == opened.binding_cwd)
        && (opened.carried_cwd is Some ==> opened.carried_cwd == Some(workspace))
    )
}

pub open spec fn finish_open_prefix(
    order: Seq<&str>,
    session: &str,
    evict_front: bool,
    end: nat,
) -> Seq<usize>
    recommends end <= order.len(),
    decreases end,
{
    if end == 0 {
        seq![]
    } else {
        let index = (end - 1) as usize;
        let prior = finish_open_prefix(order, session, evict_front, (end - 1) as nat);
        if (index == 0 && evict_front) || order[index as int]@ == session@ {
            prior
        } else {
            prior.push(index)
        }
    }
}

pub open spec fn finish_open_rule(
    evidence: &OpenFinishEvidence<'_, '_>,
    process_alive: bool,
    dead: bool,
    records: usize,
    capacity: usize,
    order: Seq<&str>,
    result: &OpenFinish<'_>,
) -> bool {
    match evidence {
        OpenFinishEvidence::Absent => result is Skip,
        OpenFinishEvidence::Unprobed => result is Probe,
        OpenFinishEvidence::Probed { opening: None, .. } => result is Skip,
        OpenFinishEvidence::Probed { opening: Some(opening), session } => {
            &&& !(result is Probe)
            &&& (result is Skip ==> publish_open_rule(opening, session, process_alive, dead, None))
            &&& (result matches OpenFinish::Publish { workspace, evict_front, retain } ==> {
                &&& publish_open_rule(opening, session, process_alive, dead, Some(*workspace))
                &&& *evict_front == (if records >= capacity && order.len() != 0 { Some(0usize) } else { None })
                &&& retain@ == finish_open_prefix(order, session.id, *evict_front is Some, order.len())
            })
        },
    }
}

pub open spec fn evict_open_rule(records: usize, capacity: usize, result: bool) -> bool {
    !result <==> records < capacity
}

pub open spec fn open_query_rule(action: Option<&str>, result: OpenQuery) -> bool {
    &&& result is Support <==> (action matches Some(name) && name@ == "support"@)
    &&& result is Current <==> (action matches Some(name) && name@ == "current"@)
    &&& result is Read <==> (action matches Some(name) && name@ == "read"@)
}

pub open spec fn read_open_record_rule(stored: &str, requested: &str, result: bool) -> bool {
    result <==> stored@ == requested@
}

}
