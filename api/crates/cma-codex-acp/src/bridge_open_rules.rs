//! Open-session decisions independent of the bridge lock and native replies.

use crate::OpenKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bridge_open_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeOpenEffects<'a> {
    pub remove_thread: Option<&'a str>,
    pub alive: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures native_open_effects_rule(thread, process_alive, closed, &result),
))]
pub fn native_open_effects(
    thread: Option<&str>,
    process_alive: bool,
    closed: bool,
) -> NativeOpenEffects<'_> {
    NativeOpenEffects {
        remove_thread: thread,
        alive: process_alive && !closed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keep_open_record_rule(stored, removed, result)))]
pub fn keep_open_record(stored: &str, removed: &str) -> bool {
    stored != removed
}

/// Once the count exceeds one, no later completion may recover eligibility.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_open_count_rule(previous, result)))]
pub fn counted_native_open(previous: usize) -> usize {
    previous.saturating_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SessionLoadPlan {
    pub fetch_models: bool,
    pub defer_metadata: bool,
    pub publish_history: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures session_load_plan_rule(kind, startup_verify, &result),
))]
pub fn plan_session_load(kind: OpenKind, startup_verify: Option<bool>) -> SessionLoadPlan {
    let ordinary = !matches!(startup_verify, Some(true));
    SessionLoadPlan {
        fetch_models: ordinary,
        defer_metadata: ordinary,
        publish_history: matches!(kind, OpenKind::Load),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures opened_thread_rule(history, resumed, result)))]
pub fn select_opened_thread<T>(history: Option<T>, resumed: Option<T>) -> Option<T> {
    match history {
        Some(thread) => Some(thread),
        None => resumed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures configured_provider_rule(raw, result)))]
pub fn configured_provider(raw: Option<&str>) -> Option<&str> {
    match raw {
        Some(name) if !name.is_empty() => Some(name),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_title_rule(raw, result)))]
pub fn has_session_title(raw: Option<&str>) -> bool {
    matches!(raw, Some(name) if !name.is_empty() && name != "New Agent")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_slot_rule(queued, capacity, result)))]
pub fn reserve_open_slot(queued: usize, capacity: usize) -> Option<usize> {
    if queued < capacity {
        Some(queued + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures release_slot_rule(queued, result)))]
pub fn release_open_slot(queued: usize) -> usize {
    queued.saturating_sub(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures generation_target_rule(kind, session, result)))]
pub fn generation_target(kind: OpenKind, session: Option<&str>) -> Option<&str> {
    if matches!(kind, OpenKind::New) {
        None
    } else {
        session
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures carry_record_rule(binding, previous, result)))]
pub fn carry_open_record(binding: Option<&str>, previous: &str) -> bool {
    matches!(binding, Some(digest) if digest == previous)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_work_blocks_rule(in_flight, result)))]
pub fn native_work_blocks_open(in_flight: usize) -> bool {
    in_flight > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_required_rule(kind, carried_live, result)))]
pub fn needs_loaded_inventory(kind: OpenKind, carried_live: bool) -> bool {
    !matches!(kind, OpenKind::New) && !carried_live
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_empty_rule(thread_count, cursor_empty, result)))]
pub fn loaded_inventory_empty(thread_count: Option<usize>, cursor_empty: bool) -> bool {
    matches!(thread_count, Some(0)) && cursor_empty
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct NativeOpenResult<'a> {
    pub session: Option<&'a str>,
    pub complete: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures native_result_rule(requested, returned, expected_cwd, returned_cwd, &result),
))]
pub fn record_native_result<'a>(
    requested: Option<&'a str>,
    returned: Option<&'a str>,
    expected_cwd: Option<&str>,
    returned_cwd: Option<&str>,
) -> NativeOpenResult<'a> {
    NativeOpenResult {
        session: match requested {
            Some(id) => Some(id),
            None => returned,
        },
        complete: returned.is_some()
            && matches!(expected_cwd, Some(expected) if matches!(returned_cwd, Some(actual) if expected == actual)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_target_rule(requested, installed, result)))]
pub fn can_install_open_session(requested: Option<&str>, installed: &str) -> bool {
    match requested {
        Some(expected) => expected == installed,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CloseOpenPlan {
    pub remember_closed_id: bool,
    pub invalidate: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures close_open_rule(current, retiring, closed_count, capacity, &result),
))]
pub fn plan_close_open(
    current: Option<&str>,
    retiring: &str,
    closed_count: usize,
    capacity: usize,
) -> CloseOpenPlan {
    let remember_closed_id = closed_count < capacity;
    CloseOpenPlan {
        remember_closed_id,
        invalidate: !remember_closed_id || matches!(current, Some(id) if id == retiring),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CompletedOpen<'a> {
    pub session: Option<&'a str>,
    pub native_session: Option<&'a str>,
    pub requested_generation: Option<u64>,
    pub installed_instance: Option<u64>,
    pub binding_cwd: &'a str,
    pub carried_cwd: Option<&'a str>,
    pub eligible: bool,
    pub invalid: bool,
    pub native_complete: bool,
    pub native_calls: usize,
    pub installs: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OpenSessionObservation<'a> {
    pub id: &'a str,
    pub cwd: Option<&'a str>,
    pub version: crate::SessionVersion,
    pub exists: bool,
    pub closing: bool,
    pub closed_during_open: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publish_open_rule(&opened, &observed, process_alive, dead, result)))]
pub fn publish_open_workspace<'a>(
    opened: CompletedOpen<'a>,
    observed: OpenSessionObservation<'_>,
    process_alive: bool,
    dead: bool,
) -> Option<&'a str> {
    if !opened.eligible
        || opened.invalid
        || !opened.native_complete
        || opened.native_calls != 1
        || opened.installs != 1
        || !matches!(opened.session, Some(id) if id == observed.id)
        || !matches!(opened.native_session, Some(id) if id == observed.id)
        || !observed.exists
        || !matches!(opened.installed_instance, Some(instance) if instance == observed.version.instance)
        || !crate::record_workspace_matches(opened.binding_cwd, observed.cwd)
        || observed.closed_during_open
        || dead
        || !process_alive
        || observed.closing
        || matches!(opened.requested_generation, Some(g) if g != observed.version.generation)
    {
        return None;
    }
    Some(opened.carried_cwd.unwrap_or(opened.binding_cwd))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpenFinishEvidence<'a, 'b> {
    Absent,
    Unprobed,
    Probed {
        opening: Option<CompletedOpen<'a>>,
        session: OpenSessionObservation<'b>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpenFinish<'a> {
    Skip,
    Probe,
    Publish {
        workspace: &'a str,
        evict_front: Option<usize>,
        retain: Vec<usize>,
    },
}

/// Rule — Plan the probe, exact publication and ordered record replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures finish_open_rule(&evidence, process_alive, dead, records, capacity, order@, &result),
))]
pub fn plan_finish_open<'a>(
    evidence: OpenFinishEvidence<'a, '_>,
    process_alive: bool,
    dead: bool,
    records: usize,
    capacity: usize,
    order: &[&str],
) -> OpenFinish<'a> {
    let (opening, session) = match evidence {
        OpenFinishEvidence::Absent => return OpenFinish::Skip,
        OpenFinishEvidence::Unprobed => return OpenFinish::Probe,
        OpenFinishEvidence::Probed {
            opening: Some(opening),
            session,
        } => (opening, session),
        OpenFinishEvidence::Probed { opening: None, .. } => return OpenFinish::Skip,
    };
    let name = session.id;
    let Some(workspace) = publish_open_workspace(opening, session, process_alive, dead) else {
        return OpenFinish::Skip;
    };
    let evict_front = if evict_open_record(records, capacity) && !order.is_empty() {
        Some(0)
    } else {
        None
    };
    let mut retain = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= order.len(),
            retain@ == finish_open_prefix(order@, name, evict_front.is_some(), index as nat),
        decreases order.len() - index,
    ))]
    while index < order.len() {
        if (index != 0 || evict_front.is_none()) && keep_open_record(order[index], name) {
            retain.push(index);
        }
        index += 1;
    }
    OpenFinish::Publish {
        workspace,
        evict_front,
        retain,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evict_open_rule(records, capacity, result)))]
pub fn evict_open_record(records: usize, capacity: usize) -> bool {
    records >= capacity
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OpenQuery {
    Support,
    Current,
    Read,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_query_rule(action, result)))]
pub fn open_query(action: Option<&str>) -> OpenQuery {
    let Some(action) = action else {
        return OpenQuery::Invalid;
    };
    if action == "support" {
        OpenQuery::Support
    } else if action == "current" {
        OpenQuery::Current
    } else if action == "read" {
        OpenQuery::Read
    } else {
        OpenQuery::Invalid
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_open_record_rule(stored, requested, result)))]
pub fn read_open_record(stored: &str, requested: &str) -> bool {
    stored == requested
}
