//! Publication decisions inside the in-memory Agent startup lock.

use cma_sandbox_domain::lease::{ActiveOpLease, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("memory_startup_ready_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryReadyAuthority<'a> {
    Missing,
    StaleFence,
    Match(&'a ActiveOpLease),
}

/// Rule — The current lease takes priority over the retained publication lease. A higher selected fence is stale before the rest of the claimed custody is compared.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    memory_ready_authority_result(current, published, claim, result),
))]
pub fn memory_ready_authority<'a>(
    current: Option<&'a ActiveOpLease>,
    published: Option<&'a ActiveOpLease>,
    claim: &ActiveOpLease,
) -> MemoryReadyAuthority<'a> {
    let selected = match current {
        Some(lease) => Some(lease),
        None => published,
    };
    let Some(lease) = selected else {
        return MemoryReadyAuthority::Missing;
    };
    let retained = lease.observe();
    let claimed = claim.observe();
    if retained.fence > claimed.fence {
        return MemoryReadyAuthority::StaleFence;
    }
    if !matches!(retained.phase, OpExecPhase::Executing)
        || retained.phase as u8 != claimed.phase as u8
        || retained.id != claimed.id
        || retained.kind as u8 != claimed.kind as u8
        || retained.fence != claimed.fence
        || retained.owner != claimed.owner
        || retained.origin != claimed.origin
        || retained.deadline_ms != claimed.deadline_ms
    {
        return MemoryReadyAuthority::Missing;
    }
    MemoryReadyAuthority::Match(lease)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryReadyReplay {
    Absent,
    Retained {
        proof_matches: bool,
        source_matches: bool,
        readback: Option<bool>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MemoryReadyClaimChecks {
    pub retained_epoch: Option<u64>,
    pub claimed_epoch: Option<u64>,
    pub hold_matches: Option<bool>,
    pub receipt_matches: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryReadyObservation {
    Claim(MemoryReadyClaimChecks),
    Proof {
        valid_open: bool,
        valid_timestamp: Option<bool>,
    },
    Pinned {
        pin_matches: bool,
        prior: MemoryReadyReplay,
    },
    Live {
        routed_receiver: bool,
        hierarchy_matches: Option<bool>,
        now_ms: i64,
        lease_until_ms: i64,
        deadline_ms: i64,
    },
    Log {
        expected: u64,
        count: Option<u64>,
        head: Option<u64>,
    },
    Command {
        first: Option<MemoryReadyCommand>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MemoryReadyCommand {
    pub has_release: bool,
    pub command_key_matches: Option<bool>,
    pub record_matches: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MemoryReadyStep {
    ReadHold,
    ReadReceipt,
    CheckProof,
    ReadTimestamp,
    ReadPinAndPrior,
    ReadPriorEvidence,
    ReadLiveCustody,
    ReadHierarchy,
    ReadLog,
    BuildPostimage,
    ReadCommandKey,
    ReadCommandRecord,
    StageWrites,
    Superseded,
    InvalidProof,
    SequenceConflict,
    Unresolved,
    Replayed,
}

/// Rule — Qualify the original claim, proof and pin before replay or live publication. Only a live claim with its exact log head and unreleased command stages the atomic writes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    memory_ready_step_result(observation, result),
))]
pub fn memory_ready_step(observation: MemoryReadyObservation) -> MemoryReadyStep {
    use MemoryReadyObservation::{Claim, Command, Live, Log, Pinned, Proof};
    use MemoryReadyStep::*;
    match observation {
        Claim(claim) => {
            if claim.retained_epoch != claim.claimed_epoch {
                return Superseded;
            }
            match claim.hold_matches {
                None => return ReadHold,
                Some(false) => return Superseded,
                Some(true) => {}
            }
            match claim.receipt_matches {
                None => ReadReceipt,
                Some(false) => Superseded,
                Some(true) => CheckProof,
            }
        }
        Proof {
            valid_open: false, ..
        } => InvalidProof,
        Proof {
            valid_open: true,
            valid_timestamp: None,
        } => ReadTimestamp,
        Proof {
            valid_open: true,
            valid_timestamp: Some(true),
        } => ReadPinAndPrior,
        Proof {
            valid_open: true,
            valid_timestamp: Some(false),
        } => InvalidProof,
        Pinned { pin_matches, prior } => match prior {
            MemoryReadyReplay::Retained {
                proof_matches,
                source_matches,
                ..
            } if !proof_matches || !source_matches => Superseded,
            MemoryReadyReplay::Retained { .. } if !pin_matches => Unresolved,
            MemoryReadyReplay::Retained { readback: None, .. } => ReadPriorEvidence,
            MemoryReadyReplay::Retained {
                readback: Some(true),
                ..
            } => Replayed,
            MemoryReadyReplay::Retained {
                readback: Some(false),
                ..
            } => Unresolved,
            MemoryReadyReplay::Absent if pin_matches => ReadLiveCustody,
            MemoryReadyReplay::Absent => Superseded,
        },
        Live {
            routed_receiver: false,
            ..
        } => Superseded,
        Live {
            hierarchy_matches: None,
            ..
        } => ReadHierarchy,
        Live {
            hierarchy_matches: Some(hierarchy_matches),
            now_ms,
            lease_until_ms,
            deadline_ms,
            ..
        } => {
            if hierarchy_matches && now_ms < lease_until_ms && now_ms < deadline_ms {
                ReadLog
            } else {
                Superseded
            }
        }
        Log {
            expected,
            count,
            head,
        } => {
            if count == Some(expected) && head == Some(expected) {
                BuildPostimage
            } else {
                SequenceConflict
            }
        }
        Command { first } => match first {
            None => StageWrites,
            Some(command) if command.has_release => Superseded,
            Some(command) => {
                match command.command_key_matches {
                    None => return ReadCommandKey,
                    Some(false) => return Superseded,
                    Some(true) => {}
                }
                match command.record_matches {
                    None => ReadCommandRecord,
                    Some(false) => Superseded,
                    Some(true) => StageWrites,
                }
            }
        },
    }
}

/// Rule — Clear a retained first message only when that message has no common command binding.
#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures memory_ready_legacy_message_result(binding, clear)))]
pub fn memory_ready_clear_legacy_message<T>(binding: Option<Option<&T>>) -> bool {
    matches!(binding, Some(None))
}

/// Rule — Reserve the next two log slots together and refuse if either slot overflows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_ready_log_slots_result(prior, result)))]
pub fn memory_ready_log_slots(prior: u64) -> Option<[u64; 2]> {
    let Some(last) = prior.checked_add(2) else {
        return None;
    };
    Some([last - 1, last])
}
