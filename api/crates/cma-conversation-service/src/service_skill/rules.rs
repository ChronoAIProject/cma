//! Plan one live skill installation from the current Agent's retained skill history.

use cma_sandbox_domain::{
    agent_skill_status::AgentSkillInstallStatus,
    profiles::SkillSource,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Skill<'a> {
    pub source: SkillSource,
    pub id: &'a str,
    pub version: Option<&'a str>,
}

// Rule — Only the latest retained attempt can supply the pending reference.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_skill_reference_rule(latest, result)))]
pub fn pending_skill_reference(latest: Option<(Skill<'_>, AgentSkillInstallStatus)>) -> Option<Skill<'_>> {
    match latest {
        Some((reference, AgentSkillInstallStatus::Pending)) => Some(reference),
        _ => None,
    }
}

// Rule — Preserve the earliest retained reference of this identifier, including its original version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_skill_reference_rule(id, history, result)))]
pub fn first_skill_reference<'a>(id: &str, history: &[Skill<'a>]) -> Option<Skill<'a>> {
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= history.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] history@[i]).id@ != id@,
        decreases history.len() - index,
    ))]
    while index < history.len() {
        let reference = history[index];
        if reference.id == id {
            return Some(reference);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SkillHistory<'a> {
    pub pending: Option<Skill<'a>>,
    pub installed: Option<Skill<'a>>,
    pub first_attempt: Option<Skill<'a>>,
    pub profile: Option<&'a str>,
    pub distinct: usize,
    pub attempts: usize,
    pub idle: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SkillPlan {
    Current,
    UpgradeDisabled,
    Busy,
    FailedBefore,
    MissingMaterial,
    Capacity,
    HistoryFull,
    Admit,
}

// Rule — Compare the complete reference, including absence of a version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_skill_rule(left, right, result)))]
pub fn same_skill(left: Skill<'_>, right: Skill<'_>) -> bool {
    if left.id != right.id || !matches!((left.source, right.source), (SkillSource::Ornn, SkillSource::Ornn)) {
        return false;
    }
    match (left.version, right.version) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}

// Rule — A retained pending retry outranks policy and activity. An unconfirmed identifier cannot be upgraded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_plan_rule(request, history, upgrades, result)))]
pub fn skill_plan(request: Skill<'_>, history: SkillHistory<'_>, upgrades: bool) -> SkillPlan {
    if let Some(pending) = history.pending {
        if same_skill(request, pending) {
            return SkillPlan::Current;
        }
    }
    if let Some(installed) = history.installed {
        let changed = match (installed.version, request.version) {
            (Some(previous), Some(next)) => previous != next,
            (None, None) => false,
            _ => true,
        };
        if !upgrades && changed {
            return SkillPlan::UpgradeDisabled;
        }
    }
    if !history.idle {
        return SkillPlan::Busy;
    }
    if let Some(installed) = history.installed {
        if same_skill(request, installed) {
            return SkillPlan::Current;
        }
    } else {
        if let Some(previous) = history.first_attempt {
            return if same_skill(request, previous) {
                SkillPlan::Current
            } else {
                SkillPlan::FailedBefore
            };
        }
        if history.profile.is_some() {
            return SkillPlan::MissingMaterial;
        }
        if history.distinct >= 32 {
            return SkillPlan::Capacity;
        }
    }
    if history.attempts >= 128 {
        SkillPlan::HistoryFull
    } else {
        SkillPlan::Admit
    }
}
