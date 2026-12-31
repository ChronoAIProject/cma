//! Decide which indexed arms and rows one bounded Agent work discovery reads.

use cma_sandbox_domain::placement::WorkScope;
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("discovery_rules_spec.rs");

/// The index that serves the outer scan of one discovery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkIndex {
    Due,
    Paced,
}

/// One row of the startup page beside the shard that its Sandbox identity gives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupRow<'a> {
    pub id: &'a [u8],
    /// The stored time as written. Its last byte names the zone.
    pub ready_at: &'a [u8],
    pub ready_ms: Option<i64>,
    pub stored_shard: Option<i64>,
    pub sandbox_shard: u16,
}

// Rule — A startup page has 1 to its maximum of rows and continues only a cursor of the same placement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_page_rule(limit, maximum, cursor_accepted, result)))]
pub fn startup_page_accepted(limit: u16, maximum: u16, cursor_accepted: Option<bool>) -> bool {
    1 <= limit && limit <= maximum && cursor_accepted != Some(false)
}

// Rule — A startup row is a candidate only with its own scanned shard and a UTC time at or after 1970.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_row_rule(scope, row, result)))]
pub fn startup_row_accepted(scope: &WorkScope<'_>, row: &StartupRow<'_>) -> bool {
    let ready = match row.ready_ms {
        Some(ready_ms) => ready_ms >= 0,
        None => false,
    };
    let time = row.ready_at;
    let utc = time.len() > 0 && time[time.len() - 1] == b'Z';
    let shard = row.sandbox_shard;
    row.id.len() > 0
        && utc
        && ready
        && row.stored_shard == Some(shard as i64)
        && scope.accepts_placement(scope.placement_revision, shard, shard)
}

// Rule — Read the due index when due work exists, otherwise the paced index, and nothing without both.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_index_rule(ordinary, paced, result)))]
pub fn discovery_index(ordinary: bool, paced: bool) -> Option<WorkIndex> {
    if ordinary {
        Some(WorkIndex::Due)
    } else if paced {
        Some(WorkIndex::Paced)
    } else {
        None
    }
}

/// The optional marker reads of one probe.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkerReads {
    pub inspection_park: bool,
    pub ownership_hints: bool,
}

// Rule — Look for a marker only when one arm has work and the feature of that marker is enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(reads => ensures marker_reads_rule(arm, inspection_park, ownership_hints, reads)))]
pub fn marker_reads(
    arm: Option<WorkIndex>,
    inspection_park: bool,
    ownership_hints: bool,
) -> MarkerReads {
    let work = arm.is_some();
    MarkerReads {
        inspection_park: work && inspection_park,
        ownership_hints: work && ownership_hints,
    }
}

/// What one discovery was asked to read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DiscoveryRequest {
    pub ordinary: bool,
    pub paced: bool,
    pub hints: bool,
    pub hints_enabled: bool,
    pub include_claimed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoveryArms {
    Empty,
    Due,
    Paced,
    Union,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DiscoveryPlan {
    pub arms: DiscoveryArms,
    pub hints: bool,
    pub unclaimed_only: bool,
}

// Rule — Read exactly the requested arms, apply hints only when they are requested and enabled, and keep claimed work only on request.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures discovery_plan_rule(request, plan)))]
pub fn discovery_plan(request: &DiscoveryRequest) -> DiscoveryPlan {
    let arms = match (request.ordinary, request.paced) {
        (true, true) => DiscoveryArms::Union,
        (true, false) => DiscoveryArms::Due,
        (false, true) => DiscoveryArms::Paced,
        (false, false) => DiscoveryArms::Empty,
    };
    DiscoveryPlan {
        arms,
        hints: request.hints && request.hints_enabled,
        unclaimed_only: !request.include_claimed,
    }
}

// Rule — Ask only for the startup owners that have a name, in their order, and ask nothing when none has one.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures startup_owners_rule(owners@, named)))]
pub fn named_startup_owners<'a>(owners: &[Option<&'a str>]) -> Option<Vec<&'a str>> {
    let mut named: Vec<&'a str> = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= owners.len(),
            owner_texts(named@) == named_owners(owners@.take(index as int)),
        decreases owners.len() - index
    ))]
    while index < owners.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(owners@.take(index as int + 1).drop_last() =~= owners@.take(index as int));
        }
        if let Some(owner) = owners[index] {
            if !owner.is_empty() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(owner_texts(named@.push(owner)) =~= owner_texts(named@).push(owner@));
                }
                named.push(owner);
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(owners@.take(owners@.len() as int) =~= owners@);
        assert(owner_texts(named@).len() == named@.len());
    }
    if named.is_empty() {
        None
    } else {
        Some(named)
    }
}

/// What one startup page was asked to read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupPageRequest {
    /// Whether Agents have an owning instance here.
    pub owned: bool,
    /// How many startup owners have ended.
    pub ended: usize,
    pub limit: u16,
}

/// Which held startup leases are free.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeLease {
    Expired,
    ExpiredOrEnded,
}

/// Which owning instances keep an Agent out of the page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForeignCustody {
    Unchecked,
    OtherInstance,
    OtherLiveInstance,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupPagePlan {
    pub lease: FreeLease,
    pub custody: ForeignCustody,
    /// One row more than the page shows that another page exists.
    pub rows: i64,
}

// Rule — An ended member holds neither its startup lease nor its Agent; every other owner of an owned scan does; read one row past the page.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures startup_page_plan_rule(request, plan)))]
pub fn startup_page_plan(request: &StartupPageRequest) -> StartupPagePlan {
    let ended = request.ended > 0;
    StartupPagePlan {
        lease: if ended {
            FreeLease::ExpiredOrEnded
        } else {
            FreeLease::Expired
        },
        custody: match (request.owned, ended) {
            (false, _) => ForeignCustody::Unchecked,
            (true, false) => ForeignCustody::OtherInstance,
            (true, true) => ForeignCustody::OtherLiveInstance,
        },
        rows: request.limit as i64 + 1,
    }
}

/// The step that a refused acquisition was tried with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RefusedStep {
    pub status: AgentStatus,
    pub operation: bool,
    pub skill: bool,
    pub first_message: bool,
}

/// How the stored operation must stand for the refusal to hold.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldOperation {
    Exact,
    NotStarting,
    Unchecked,
}

/// Whether a ready Agent must still have the refused step, or none that is open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldStep {
    Exact,
    NoneOpen,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HeldReady {
    pub skill: HeldStep,
    pub first_message: HeldStep,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CooldownMatch {
    pub operation: HeldOperation,
    pub ready: Option<HeldReady>,
}

// Rule — A refusal holds only the same step: its exact operation, and for a ready Agent its exact skill and first message, or their absence.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures cooldown_match_rule(step, held)))]
pub fn cooldown_match(step: &RefusedStep) -> CooldownMatch {
    let operation = if step.operation {
        HeldOperation::Exact
    } else if matches!(step.status, AgentStatus::Starting) {
        HeldOperation::NotStarting
    } else {
        HeldOperation::Unchecked
    };
    let skill = if step.skill {
        HeldStep::Exact
    } else {
        HeldStep::NoneOpen
    };
    let first_message = if step.first_message {
        HeldStep::Exact
    } else {
        HeldStep::NoneOpen
    };
    let ready = if matches!(step.status, AgentStatus::Ready) {
        Some(HeldReady {
            skill,
            first_message,
        })
    } else {
        None
    };
    CooldownMatch { operation, ready }
}
