//! Who may capture a Home Backup, and which captured record may replace the stored one.

use cma_sandbox_domain::home_backup::{
    HomeBackup, HomeBackupCustody, HomeBackupError, HomeBackupHome, HomeBackupLease,
    HomeBackupSchedule, HomeBackupScheduleState, HomeBackupState,
};

use super::expiry_rules::HomeBackupTimeTest;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capture_rules_spec.rs");

/// What happens to both leases when a capture step is stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeBackupCaptureLease {
    Keep,
    Release,
    Refuse,
}

// Rule — A capture claim needs two canonical times, and it must end after it starts.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures home_backup_capture_period_rule(now, until, result)
))]
pub fn home_backup_capture_period(
    now: Option<u64>,
    until: Option<u64>,
) -> Result<u64, HomeBackupError> {
    let (Some(now), Some(until)) = (now, until) else {
        return Err(HomeBackupError::Invalid("noncanonical timestamp"));
    };
    if until <= now {
        return Err(HomeBackupError::Conflict);
    }
    Ok(now)
}

// Rule — On the database clock the capture is due, the new lease still runs and an earlier lease has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(tests =>
    ensures home_backup_capture_due_rule(until, tests)
))]
pub fn home_backup_capture_due(until: &str) -> [HomeBackupTimeTest<'_>; 3] {
    [
        HomeBackupTimeTest {
            operator: "$lte",
            time: "$next_due_at",
            clock: None,
        },
        HomeBackupTimeTest {
            operator: "$gt",
            time: until,
            clock: None,
        },
        HomeBackupTimeTest {
            operator: "$lte",
            time: "$lease.expires_at",
            clock: None,
        },
    ]
}

// Rule — A capture step is stored only while its lease runs on the caller's clock and on the database clock.
#[cfg_attr(verus_keep_ghost, verus_spec(tests =>
    ensures home_backup_capture_live_rule(now, tests)
))]
pub fn home_backup_capture_live(now: &str) -> [HomeBackupTimeTest<'_>; 2] {
    [
        HomeBackupTimeTest {
            operator: "$gt",
            time: "$lease.expires_at",
            clock: Some(now),
        },
        HomeBackupTimeTest {
            operator: "$gt",
            time: "$lease.expires_at",
            clock: None,
        },
    ]
}

// Rule — An unfinished capture may change hands only inside its own schedule and after its lease has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_capture_takeover_rule(previous, schedule_id, lease_ends, now, allowed)
))]
pub fn home_backup_capture_takeover_allowed(
    previous: &HomeBackup,
    schedule_id: &str,
    lease_ends: Option<u64>,
    now: u64,
) -> bool {
    let running = match lease_ends {
        Some(end) => end > now,
        None => false,
    };
    previous.sandbox_id.as_str() == schedule_id
        && matches!(
            previous.state,
            HomeBackupState::Requested | HomeBackupState::Creating
        )
        && !running
}

// Rule — A new capture belongs to the leased schedule and its Home, and starts from a pristine request.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_capture_plan_rule(schedule, has_backup, backup, allowed)
))]
pub fn home_backup_capture_plan_allowed(
    schedule: &HomeBackupSchedule,
    has_backup: bool,
    backup: &HomeBackup,
) -> bool {
    let Some(lease) = &schedule.lease else {
        return false;
    };
    !has_backup
        && schedule.in_flight.is_none()
        && backup.sandbox_id.as_str() == schedule.id.as_str()
        && backup.epoch == lease.fence
        && matches!(backup.state, HomeBackupState::Requested)
        && backup.revision == 1
        && backup.lease.is_none()
        && backup.next_fence == 1
        && backup.source.home_source_id.as_str() == schedule.home.home_source_id.as_str()
        && backup.source.home_identity.as_str() == schedule.home.home_identity.as_str()
}

// Rule — Two optional texts agree when both are absent or both hold the same text.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures home_backup_optional_text_rule(left, right, same)
))]
pub fn home_backup_same_optional_text(left: &Option<String>, right: &Option<String>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left.as_str() == right.as_str(),
        _ => false,
    }
}

// Rule — Two leases agree in holder, token, fence and end, or both are absent.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures home_backup_same_lease_rule(left, right, same)
))]
pub fn home_backup_same_lease(
    left: &Option<HomeBackupLease>,
    right: &Option<HomeBackupLease>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.holder.as_str() == right.holder.as_str()
                && left.token.as_str() == right.token.as_str()
                && left.fence == right.fence
                && left.expires_at.as_str() == right.expires_at.as_str()
        }
        _ => false,
    }
}

// Rule — Two custody records name the same encryption key and the same keys in the same order.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures home_backup_same_custody_rule(left, right, same)
))]
pub fn home_backup_same_custody(left: &HomeBackupCustody, right: &HomeBackupCustody) -> bool {
    if !home_backup_same_optional_text(
        &left.encryption_key_version_id,
        &right.encryption_key_version_id,
    ) || left.auth_key_ids.len() != right.auth_key_ids.len()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.auth_key_ids@.len(),
            left.auth_key_ids@.len() == right.auth_key_ids@.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] left.auth_key_ids@[i])@ == right.auth_key_ids@[i]@,
        decreases left.auth_key_ids@.len() - index,
    ))]
    while index < left.auth_key_ids.len() {
        let same_key = left.auth_key_ids[index].as_str() == right.auth_key_ids[index].as_str();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(same_key == (left.auth_key_ids@[index as int]@ == right.auth_key_ids@[index as int]@));
        }
        if !same_key {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A schedule keeps its identity, its Home, its active state and its fence while it is captured.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures home_backup_capture_schedule_rule(claimed, schedule, same)
))]
pub fn home_backup_capture_schedule_matches(
    claimed: &HomeBackupSchedule,
    schedule: &HomeBackupSchedule,
) -> bool {
    let before: &HomeBackupHome = &claimed.home;
    let after: &HomeBackupHome = &schedule.home;
    schedule.id.as_str() == claimed.id.as_str()
        && after.mode.as_str() == before.mode.as_str()
        && after.home_source_id.as_str() == before.home_source_id.as_str()
        && after.home_identity.as_str() == before.home_identity.as_str()
        && home_backup_same_optional_text(&after.source_reference, &before.source_reference)
        && matches!(schedule.state, HomeBackupScheduleState::Active)
        && schedule.next_fence == claimed.next_fence
}

// Rule — A captured record keeps the immutable intent of the claimed one.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures home_backup_capture_intent_rule(previous, backup, same)
))]
pub fn home_backup_capture_intent_matches(previous: &HomeBackup, backup: &HomeBackup) -> bool {
    backup.id.as_str() == previous.id.as_str()
        && backup.sandbox_id.as_str() == previous.sandbox_id.as_str()
        && backup.epoch == previous.epoch
        && backup.source.home_source_id.as_str() == previous.source.home_source_id.as_str()
        && backup.source.home_identity.as_str() == previous.source.home_identity.as_str()
        && backup.source.runtime_generation == previous.source.runtime_generation
        && backup.source.runtime_version.as_str() == previous.source.runtime_version.as_str()
        && backup.source.boot_id.as_str() == previous.source.boot_id.as_str()
        && home_backup_same_custody(&backup.custody, &previous.custody)
        && backup.cut.requested_at.as_str() == previous.cut.requested_at.as_str()
        && backup.storage.snapshot_name.as_str() == previous.storage.snapshot_name.as_str()
        && backup.storage.snapshot_class.as_str() == previous.storage.snapshot_class.as_str()
        && backup.restore_pins == previous.restore_pins
        && backup.next_fence == previous.next_fence
}

// Rule — A capture moves forward only, and only a ready backup may change the schedule's ready pointer.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_capture_step_rule(claimed, previous, schedule, backup, allowed)
))]
pub fn home_backup_capture_step_allowed(
    claimed: &HomeBackupSchedule,
    previous: HomeBackupState,
    schedule: &HomeBackupSchedule,
    backup: HomeBackupState,
) -> bool {
    let forward = match previous {
        HomeBackupState::Requested => {
            matches!(backup, HomeBackupState::Creating | HomeBackupState::Failed)
        }
        HomeBackupState::Creating => matches!(
            backup,
            HomeBackupState::Creating | HomeBackupState::Ready | HomeBackupState::Failed
        ),
        _ => false,
    };
    let same_pointer =
        home_backup_same_optional_text(&schedule.last_ready_at, &claimed.last_ready_at)
            && home_backup_same_optional_text(
                &schedule.last_ready_backup_id,
                &claimed.last_ready_backup_id,
            );
    forward && (same_pointer || matches!(backup, HomeBackupState::Ready))
}

// Rule — A capture can advance only for the original schedule and immutable intent, along a permitted state transition.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_capture_transition_rule(claimed, previous, schedule, backup, allowed)
))]
pub fn home_backup_capture_transition_allowed(
    claimed: &HomeBackupSchedule,
    previous: &HomeBackup,
    schedule: &HomeBackupSchedule,
    backup: &HomeBackup,
) -> bool {
    home_backup_capture_schedule_matches(claimed, schedule)
        && home_backup_capture_intent_matches(previous, backup)
        && home_backup_capture_step_allowed(claimed, previous.state, schedule, backup.state)
}

// Rule — Only a ready backup fixes the retention of its history. A failed or running capture leaves the history alone.
#[cfg_attr(verus_keep_ghost, verus_spec(fixes =>
    ensures home_backup_capture_retention_rule(state, fixes)
))]
pub fn home_backup_capture_fixes_retention(state: HomeBackupState) -> bool {
    matches!(state, HomeBackupState::Ready)
}

// Rule — A finished capture releases both leases. An unfinished one keeps both leases and its place in the schedule.
#[cfg_attr(verus_keep_ghost, verus_spec(lease =>
    ensures home_backup_capture_lease_rule(claimed, previous, schedule, backup, lease)
))]
pub fn home_backup_capture_lease(
    claimed: &HomeBackupSchedule,
    previous: &HomeBackup,
    schedule: &HomeBackupSchedule,
    backup: &HomeBackup,
) -> HomeBackupCaptureLease {
    if matches!(
        backup.state,
        HomeBackupState::Ready | HomeBackupState::Failed
    ) {
        let points_here = match &schedule.last_ready_backup_id {
            Some(id) => id.as_str() == backup.id.as_str(),
            None => false,
        };
        if schedule.in_flight.is_some()
            || matches!(backup.state, HomeBackupState::Ready)
                && !(points_here
                    && home_backup_same_optional_text(
                        &schedule.last_ready_at,
                        &backup.cut.ready_at,
                    ))
        {
            return HomeBackupCaptureLease::Refuse;
        }
        return HomeBackupCaptureLease::Release;
    }
    let in_place = match &schedule.in_flight {
        Some(flight) => flight.backup_id.as_str() == backup.id.as_str(),
        None => false,
    };
    if in_place
        && home_backup_same_lease(&schedule.lease, &claimed.lease)
        && home_backup_same_lease(&backup.lease, &previous.lease)
    {
        HomeBackupCaptureLease::Keep
    } else {
        HomeBackupCaptureLease::Refuse
    }
}
