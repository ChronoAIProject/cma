//! Decide whether a settled owner Stop still closes its slot on the runtime after a Pause and a Revive.
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus},
};

use crate::{
    agent_control_lineage::rules::stored_text,
    agent_control_transaction::restart_pin::rules::{same_runtime, EffectRuntime},
    agent_receiver_pause::rules::{full_digest, BoundRuntime},
    agent_restart_predecessor::rules::{same_evidence, StopEvidence},
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The Agent whose Stop is carried.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClosedAgent<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub status: AgentStatus,
    pub reason: Option<&'a str>,
    pub settled: bool,
    pub revision: u64,
    pub conversation: Option<&'a str>,
    pub incarnation: Option<u64>,
}

/// The stored proof that a stopped slot stayed closed on a later runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredClosure<'a> {
    pub stop: StopEvidence<'a>,
    pub revision: u64,
    pub worktree: &'a str,
    pub conversation: &'a str,
    pub incarnation: u64,
    pub runtime: EffectRuntime<'a>,
    pub binding: BoundRuntime<'a>,
    pub pause: EffectRuntime<'a>,
    pub revive_fence: u64,
    pub dispatch: &'a [u8],
    pub receipt: &'a [u8],
}

/// The place of the Pause that a new Revive follows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseSource {
    /// The committed Pause of this Sandbox.
    Committed,
    /// The Pause that a rolled back Revive kept.
    Kept,
    /// A rolled back Revive that followed no Pause.
    Absent,
    /// A rolled back Revive that lost the Pause it followed.
    Lost,
}

/// The place of the binding on which an Agent was stopped.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingSource {
    /// The binding that this Revive replaced.
    Replaced,
    /// An earlier binding, found through the Revives after it.
    Earlier,
}

// Rule — Only a settled Stop that the owner asked for closes a slot.
#[cfg_attr(verus_keep_ghost, verus_spec(stopped => ensures stop_runtime_owner_rule(agent, stopped)))]
pub fn owner_stopped(agent: &ClosedAgent<'_>) -> bool {
    matches!(agent.status, AgentStatus::Stopped)
        && stored_text(agent.reason, "owner")
        && agent.settled
}

// Rule — A runtime follows another one only on the same named Home of the same Sandbox, with a later start and another named boot.
#[cfg_attr(verus_keep_ghost, verus_spec(later => ensures stop_runtime_later_rule(runtime, previous, later)))]
pub fn successor_of(runtime: &EffectRuntime<'_>, previous: &EffectRuntime<'_>) -> bool {
    runtime.sandbox == previous.sandbox
        && !runtime.home.is_empty()
        && runtime.home == previous.home
        && runtime.generation > previous.generation
        && !runtime.boot.is_empty()
        && runtime.boot != previous.boot
}

// Rule — A Stop ran on the runtime that its evidence names.
#[cfg_attr(verus_keep_ghost, verus_spec(runtime => ensures stop_runtime_origin_rule(stop, runtime)))]
pub fn stopped_on<'a>(stop: &StopEvidence<'a>) -> EffectRuntime<'a> {
    EffectRuntime {
        sandbox: stop.sandbox,
        generation: stop.generation,
        home: stop.home,
        boot: stop.boot,
    }
}

// Rule — A binding is the one of a Stop only with the same start and the same boot.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures stop_runtime_binding_rule(binding, stop, same)))]
pub fn binding_of_stop(binding: &BoundRuntime<'_>, stop: &StopEvidence<'_>) -> bool {
    binding.generation == Some(stop.generation) && stored_text(binding.boot, stop.boot)
}

// Rule — A stored closure counts only for the same Stop of the unchanged Agent, on a runtime after both the Stop and the Pause, and with both digests.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures stop_runtime_closure_rule(agent, stop, closure, precedes, holds)))]
pub fn closure_holds(
    agent: &ClosedAgent<'_>,
    stop: &StopEvidence<'_>,
    closure: &StoredClosure<'_>,
    precedes: bool,
) -> bool {
    let unchanged = closure.revision == agent.revision
        && closure.worktree == agent.worktree
        && stored_text(agent.conversation, closure.conversation)
        && closure.incarnation > 0
        && agent.incarnation == Some(closure.incarnation);
    let later = successor_of(&closure.runtime, &closure.pause)
        && successor_of(&closure.runtime, &stopped_on(stop))
        && closure.pause.home == stop.home
        && closure.pause.generation >= stop.generation;
    same_evidence(&closure.stop, stop)
        && unchanged
        && later
        && binding_of_stop(&closure.binding, stop)
        && precedes
        && full_digest(Some(closure.dispatch))
        && full_digest(Some(closure.receipt))
}

// Rule — A closure qualifies a Restart only while the Sandbox still runs its runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified => ensures stop_runtime_running_rule(closure, running, qualified)))]
pub fn running_closure<T>(closure: Option<T>, running: bool) -> Option<T> {
    match closure {
        Some(closure) if running => Some(closure),
        _ => None,
    }
}

// Rule — A Restart takes the binding of a closure only for the same runtime, Stop and conversation, and with the binding of that Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures stop_runtime_relay_rule(conversation, stop, qualified, closure, named)))]
pub fn relay_closure_named(
    conversation: &str,
    stop: &StopEvidence<'_>,
    qualified: Option<EffectRuntime<'_>>,
    closure: &StoredClosure<'_>,
) -> bool {
    let same = match qualified {
        Some(runtime) => same_runtime(&runtime, &closure.runtime),
        None => false,
    };
    same && same_evidence(stop, &closure.stop)
        && conversation == closure.conversation
        && binding_of_stop(&closure.binding, stop)
}

// Rule — A Revive after a rolled back one follows the Pause that this one kept, and it is refused when that Pause is lost.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures stop_runtime_pause_rule(status, lease, predecessor, kept, source)))]
pub fn pause_source(
    status: SandboxStatus,
    lease: Option<(MajorOpKind, OpExecPhase)>,
    predecessor: Option<MajorOpKind>,
    kept: bool,
) -> PauseSource {
    let rolled_back = matches!(status, SandboxStatus::Paused)
        && matches!(
            lease,
            Some((MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback))
        );
    if !rolled_back {
        PauseSource::Committed
    } else if kept {
        PauseSource::Kept
    } else if matches!(predecessor, Some(MajorOpKind::PauseSandbox)) {
        PauseSource::Lost
    } else {
        PauseSource::Absent
    }
}

// Rule — A closure is repaired only for a Stop that a rollback proved and that no owner Stop replaced, and only when its runtime is gone.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures stop_runtime_repair_rule(agent, finality, acknowledged, running, needed)))]
pub fn repair_needed(
    agent: &ClosedAgent<'_>,
    finality: bool,
    acknowledged: bool,
    running: bool,
) -> bool {
    finality && !acknowledged && owner_stopped(agent) && !running
}

// Rule — A closure of this revision or a later one is not repaired again.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures stop_runtime_repeat_rule(stored, revision, current)))]
pub fn closure_current(stored: Option<u64>, revision: u64) -> bool {
    match stored {
        Some(stored) => stored >= revision,
        None => false,
    }
}

// Rule — The Stop ran on the replaced binding when the Pause stopped its runtime. Otherwise an earlier closure of the same slot has to end on that runtime before the Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures stop_runtime_source_rule(agent, stop, pause, replaced, pause_fence, earlier, source)))]
pub fn binding_source(
    agent: &ClosedAgent<'_>,
    stop: &StopEvidence<'_>,
    pause: &EffectRuntime<'_>,
    replaced: &BoundRuntime<'_>,
    pause_fence: u64,
    earlier: Option<&StoredClosure<'_>>,
) -> Option<BindingSource> {
    let origin = stopped_on(stop);
    if same_runtime(pause, &origin) {
        return Some(BindingSource::Replaced);
    }
    match earlier {
        Some(old)
            if same_runtime(&old.runtime, &origin)
                && old.stop.agent == agent.agent
                && old.stop.workspace == agent.workspace
                && old.worktree == agent.worktree
                && stored_text(agent.conversation, old.conversation)
                && old.revive_fence < pause_fence
                && old.binding.runtime == replaced.runtime
                && old.binding.version == replaced.version
                && successor_of(pause, &origin) =>
        {
            Some(BindingSource::Earlier)
        }
        _ => None,
    }
}

// Rule — The Revives since a Stop are one more than the starts between, with the present one, and they fit in one page.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures stop_runtime_count_rule(replaced, stopped, page, count)))]
pub fn revives_since(replaced: Option<u64>, stopped: u64, page: u16) -> Option<u32> {
    match replaced {
        Some(replaced) if replaced >= stopped && replaced - stopped < page as u64 => {
            let count = replaced - stopped + 2;
            if count <= page as u64 {
                Some(count as u32)
            } else {
                None
            }
        }
        _ => None,
    }
}

// Rule — The Revives since a Stop count only when every one of them was read.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures stop_runtime_page_rule(found, count, complete)))]
pub fn every_revive_read(found: usize, count: u32) -> bool {
    found == count as usize
}

// Rule — Every event since the Stop has to be a Revive. The latest is the one of the present binding and the one before it is the one of the replaced binding.
#[cfg_attr(verus_keep_ghost, verus_spec(expected => ensures stop_runtime_event_rule(index, revived, at, present, replaced, expected)))]
pub fn revive_expected(
    index: usize,
    revived: bool,
    at: &str,
    present: &str,
    replaced: &str,
) -> bool {
    match index {
        0 => revived && at == present,
        1 => revived && at == replaced,
        _ => revived,
    }
}

/// What one event since the Stop says about the time of the stopped binding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviveStep {
    Refuse,
    Continue,
    UseThisTime,
}

// Rule — The events come with the latest first, and only the last of them, which is the earliest, gives the time of the stopped binding.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures stop_runtime_position_rule(place, revived, at, present, replaced, step)))]
pub fn revive_step(
    place: (usize, usize),
    revived: bool,
    at: &str,
    present: &str,
    replaced: &str,
) -> ReviveStep {
    let (index, length) = place;
    if !revive_expected(index, revived, at, present, replaced) {
        ReviveStep::Refuse
    } else if length > 0 && index == length - 1 {
        ReviveStep::UseThisTime
    } else {
        ReviveStep::Continue
    }
}

// Rule — A Revive carries closures only while its Pause is held and ended before it, to the later runtime that the Sandbox now runs, and with both digests.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures stop_runtime_carry_rule(runtime, pause, (held, earlier), running, dispatch, receipt, admitted)))]
pub fn carry_admitted(
    runtime: &EffectRuntime<'_>,
    pause: &EffectRuntime<'_>,
    held: bool,
    earlier: bool,
    running: bool,
    dispatch: &[u8],
    receipt: &[u8],
) -> bool {
    held && earlier
        && full_digest(Some(dispatch))
        && full_digest(Some(receipt))
        && successor_of(runtime, pause)
        && running
}

// Rule — A Revive carries only a slot that the owner stopped and that it does not open again.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures stop_runtime_slot_rule(agent, reopened, kept)))]
pub fn slot_kept(agent: &ClosedAgent<'_>, reopened: bool) -> bool {
    owner_stopped(agent) && !reopened
}

// Rule — A Stop is carried only from the runtime that this Pause stopped, and only for a numbered incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(incarnation => ensures stop_runtime_incarnation_rule(agent, stop, earlier, pause, incarnation)))]
pub fn carried_incarnation(
    agent: &ClosedAgent<'_>,
    stop: &StopEvidence<'_>,
    earlier: Option<EffectRuntime<'_>>,
    pause: &EffectRuntime<'_>,
) -> Option<u64> {
    let closed_on = match earlier {
        Some(runtime) => runtime,
        None => stopped_on(stop),
    };
    match agent.incarnation {
        Some(incarnation) if incarnation > 0 && same_runtime(&closed_on, pause) => {
            Some(incarnation)
        }
        _ => None,
    }
}

// Rule — The binding of a Stop stays the one of its first closure, and without one it is the binding that this Pause stopped.
#[cfg_attr(verus_keep_ghost, verus_spec(binding => ensures stop_runtime_first_rule(earlier, paused, binding)))]
pub fn first_binding<T>(earlier: Option<T>, paused: T) -> T {
    match earlier {
        Some(binding) => binding,
        None => paused,
    }
}

/// The search for the events since which the runtimes of a Sandbox ran.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartSearch {
    pub kinds: [&'static str; 6],
    /// The order of the sequence numbers.
    pub order: i32,
    pub limit: u32,
}

// Rule — The search reads every kind of event that starts a runtime or ends one, the latest first, before it is cut to the asked number. So no start between two Revives stays hidden.
#[cfg_attr(verus_keep_ghost, verus_spec(search => ensures stop_runtime_search_rule(count, search)))]
pub fn start_search(count: u32) -> StartSearch {
    StartSearch {
        kinds: [
            "revived",
            "rotated",
            "home_restored",
            "runtime_recovery_admitted",
            "runtime_recovery_quiesced",
            "failed",
        ],
        order: -1,
        limit: count,
    }
}

// Rule — A closed slot may be carried by a Revive only in the same Sandbox and for the same owner.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures stopped_carry_parent_rule(agent_sandbox, agent_owner, sandbox, owner, same)))]
pub fn stopped_carry_parent(
    agent_sandbox: &str,
    agent_owner: &str,
    sandbox: &str,
    owner: &str,
) -> bool {
    agent_sandbox == sandbox && agent_owner == owner
}
