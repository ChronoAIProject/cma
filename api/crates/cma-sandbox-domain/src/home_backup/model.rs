use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof_decl {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof_decl;
}

#[allow(unused_imports)]
use proof_annotations::*;

#[cfg(verus_keep_ghost)]
include!("model_spec.rs");

use super::clock_value::stored_timestamp;
pub use super::clock_value::timestamp;
use crate::backup_retention::backup_counter_successor;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[doc(hidden)]
pub const MAX_RETENTION_SECONDS: u64 = 30 * 24 * 60 * 60;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackupSchedule {
    pub id: String,
    pub home: HomeBackupHome,
    pub state: HomeBackupScheduleState,
    pub next_due_at: String,
    pub last_ready_at: Option<String>,
    pub last_ready_backup_id: Option<String>,
    pub lease: Option<HomeBackupLease>,
    pub next_fence: u64,
    pub in_flight: Option<HomeBackupInFlight>,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackupHome {
    pub mode: String,
    pub home_source_id: String,
    pub home_identity: String,
    pub source_reference: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum HomeBackupScheduleState {
    Active,
    Retiring,
    Erasing,
    Restoring,
    Closed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackupLease {
    pub holder: String,
    pub token: String,
    pub fence: u64,
    pub expires_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackupInFlight {
    pub backup_id: String,
    pub phase: HomeBackupPhase,
    pub started_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum HomeBackupPhase {
    Requested,
    Creating,
    Observing,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackup {
    pub id: String,
    pub sandbox_id: String,
    pub epoch: u64,
    pub source: HomeBackupSource,
    pub cut: HomeBackupCut,
    pub storage: HomeBackupStorage,
    pub custody: HomeBackupCustody,
    pub retention: HomeBackupRetention,
    pub state: HomeBackupState,
    pub restore_pins: u32,
    pub lease: Option<HomeBackupLease>,
    pub next_fence: u64,
    pub revision: u64,
    pub failure: Option<HomeBackupFailure>,
    pub erasure: Option<HomeBackupErasure>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackupSource {
    pub home_source_id: String,
    pub home_identity: String,
    pub runtime_generation: u64,
    pub runtime_version: String,
    pub boot_id: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackupCut {
    pub requested_at: String,
    pub source_creation_time: Option<String>,
    pub ready_at: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackupStorage {
    pub snapshot_name: String,
    pub snapshot_class: String,
    pub source_reference: Option<String>,
    pub restore_size_bytes: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackupCustody {
    pub encryption_key_version_id: Option<String>,
    pub auth_key_ids: Vec<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackupRetention {
    pub class: HomeBackupRetentionClass,
    pub expires_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum HomeBackupState {
    Requested,
    Creating,
    Ready,
    Failed,
    Expiring,
    Deleted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeBackupErasure {
    pub erased_at: String,
    pub receipt: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum HomeBackupRetentionClass {
    Short,
    Hourly,
    Daily,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum HomeBackupFailure {
    SourceChanged,
    CopyTimedOut,
    SourceUnavailable,
    CopyUnavailable,
    CopyMissing,
    CaptureCancelled,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum HomeBackupError {
    #[cfg_attr(not(verus_keep_ghost), error("invalid home backup: {0}"))]
    Invalid(&'static str),
    #[cfg_attr(not(verus_keep_ghost), error("home backup authority changed"))]
    Conflict,
    #[cfg_attr(not(verus_keep_ghost), error("home backup counter exhausted"))]
    Exhausted,
    #[cfg_attr(not(verus_keep_ghost), error("home backup store unavailable"))]
    Unavailable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("home backup transaction outcome unknown")
    )]
    CommitUnknown,
}

impl HomeBackupSchedule {
    /// Fence capture before any retirement effect. Preserve the revoked lease
    /// as the fixed drain deadline for already dispatched external calls.
    /// Repeated retirement attempts must never extend that deadline.
    // formal: core — Validate the incumbent and any fresh retirement while preserving exact replays. | home_backup::model::HomeBackupSchedule::plan_retirement
    pub fn retiring(&self) -> Result<Self, HomeBackupError> {
        self.validate()?;
        match self.clone().plan_retirement()? {
            HomeBackupRetirementPlan::Existing(schedule) => Ok(schedule),
            HomeBackupRetirementPlan::Advance(schedule) => {
                schedule.validate()?;
                Ok(schedule)
            }
        }
    }

    // formal: core — Validate the actual schedule and stored lease in order. | home_backup::model::HomeBackupSchedule::validate_checked_schedule
    pub fn validate(&self) -> Result<(), HomeBackupError> {
        self.validate_checked_schedule(validate_lease)
    }

    // formal: core — Validate the incumbent and publish both counters and the checked offered lease together. | home_backup::model::HomeBackupSchedule::plan_claim
    pub fn claim(&mut self, now: &str, lease: HomeBackupLease) -> Result<(), HomeBackupError> {
        self.validate()?;
        let claim = self.plan_claim(now, lease, validate_lease)?;
        self.next_fence = claim.next_fence;
        self.revision = claim.revision;
        self.lease = Some(claim.lease);
        self.validate()
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[doc(hidden)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeBackupRetirementPlan {
    Existing(HomeBackupSchedule),
    Advance(HomeBackupSchedule),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[doc(hidden)]
#[derive(Debug, PartialEq, Eq)]
pub struct HomeBackupScheduleClaim {
    pub next_fence: u64,
    pub revision: u64,
    pub lease: HomeBackupLease,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl HomeBackupSchedule {
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        requires forall|lease: &HomeBackupLease| #[trigger] validate.requires((lease,)),
        ensures backup_schedule_validation_rule(self, validate, result)
    ))]
    #[doc(hidden)]
    pub fn validate_checked_schedule(
        &self,
        validate: impl FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
    ) -> Result<(), HomeBackupError> {
        self.validate_schedule_prefix()?;
        check_backup_authority(&self.lease, self.next_fence, validate)?;
        self.validate_schedule_suffix()
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_schedule_prefix_rule(self, result)))]
    #[doc(hidden)]
    pub fn validate_schedule_prefix(&self) -> Result<(), HomeBackupError> {
        nonempty(self.id.as_str())?;
        nonempty(self.home.mode.as_str())?;
        nonempty(self.home.home_source_id.as_str())?;
        nonempty(self.home.home_identity.as_str())?;
        if let Some(reference) = &self.home.source_reference {
            nonempty(reference.as_str())?;
        }
        stored_timestamp(self.next_due_at.as_str())?;
        counter(self.revision)?;
        counter(self.next_fence)?;
        if self.last_ready_at.is_some() != self.last_ready_backup_id.is_some() {
            return Err(HomeBackupError::Invalid("incomplete latest ready point"));
        }
        if let Some(ready) = &self.last_ready_at {
            stored_timestamp(ready.as_str())?;
        }
        if let Some(id) = &self.last_ready_backup_id {
            nonempty(id.as_str())?;
        }
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_schedule_suffix_rule(self, result)))]
    #[doc(hidden)]
    pub fn validate_schedule_suffix(&self) -> Result<(), HomeBackupError> {
        if let Some(flight) = &self.in_flight {
            nonempty(flight.backup_id.as_str())?;
            let checked_start = stored_timestamp(flight.started_at.as_str());
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(checked_start == backup_timestamp_value(self.in_flight->Some_0.started_at@));
            }
            checked_start?;
        }
        if matches!(self.state, HomeBackupScheduleState::Closed)
            && (self.lease.is_some() || self.in_flight.is_some())
        {
            return Err(HomeBackupError::Invalid("closed schedule retains capture authority"));
        }
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        requires forall|offered: &HomeBackupLease| #[trigger] validate.requires((offered,)),
        ensures backup_schedule_claim_rule(self, now, &lease, validate, &result)
    ))]
    #[doc(hidden)]
    pub fn plan_claim(
        &self,
        now: &str,
        lease: HomeBackupLease,
        validate: impl FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
    ) -> Result<HomeBackupScheduleClaim, HomeBackupError> {
        let checked_now = stored_timestamp(now);
        let at = checked_now?;
        if !matches!(self.state, HomeBackupScheduleState::Active) {
            return Err(HomeBackupError::Conflict);
        }
        let checked_due = stored_timestamp(self.next_due_at.as_str());
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(checked_due == backup_timestamp_value(self.next_due_at@));
        }
        if checked_due? > at {
            return Err(HomeBackupError::Conflict);
        }
        if let Some(previous) = &self.lease {
            let checked_expiry = stored_timestamp(previous.expires_at.as_str());
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(checked_expiry == backup_timestamp_value(self.lease->Some_0.expires_at@));
            }
            if let Ok(expires) = checked_expiry {
                if expires > at {
                    return Err(HomeBackupError::Conflict);
                }
            }
        }
        proof_decl! { let ghost probe = validate; }
        let checked_offer = validate(&lease);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(probe.ensures((&lease,), checked_offer));
            assert(exists|offered: &HomeBackupLease|
                *offered == lease && #[trigger] probe.ensures((offered,), checked_offer));
        }
        checked_offer?;
        if stored_timestamp(lease.expires_at.as_str())? <= at || lease.fence != self.next_fence {
            return Err(HomeBackupError::Conflict);
        }
        let next_fence = backup_counter_successor(self.next_fence).ok_or(HomeBackupError::Exhausted)?;
        let revision = backup_counter_successor(self.revision).ok_or(HomeBackupError::Exhausted)?;
        Ok(HomeBackupScheduleClaim { next_fence, revision, lease })
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_retirement_rule(&self, &result)))]
    #[doc(hidden)]
    pub fn plan_retirement(self) -> Result<HomeBackupRetirementPlan, HomeBackupError> {
        match self.state {
            HomeBackupScheduleState::Retiring => return Ok(HomeBackupRetirementPlan::Existing(self)),
            HomeBackupScheduleState::Active => {}
            _ => return Err(HomeBackupError::Conflict),
        }
        let mut next = self;
        next.state = HomeBackupScheduleState::Retiring;
        next.next_fence = backup_counter_successor(next.next_fence).ok_or(HomeBackupError::Exhausted)?;
        next.revision = backup_counter_successor(next.revision).ok_or(HomeBackupError::Exhausted)?;
        Ok(HomeBackupRetirementPlan::Advance(next))
    }
}

impl HomeBackup {
    // formal: core — Render the deterministic identity and count the distinct custody keys for the checked record, then check its times, evidence and lease in order. | home_backup::model::HomeBackup::validate_fields
    pub fn validate(&self) -> Result<(), HomeBackupError> {
        let identity = format!("hb-{}-{}", self.sandbox_id, self.epoch);
        let distinct = self.custody.auth_key_ids.iter().collect::<std::collections::BTreeSet<_>>().len();
        self.validate_fields(&identity, distinct)?;
        self.validate_capture_history()?;
        self.validate_state_evidence()?;
        validate_authority(&self.lease, self.next_fence)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl HomeBackup {
    /// Refuse the first missing, unbounded or duplicate field of a retained record.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_record_fields_rule(self, identity, distinct, result)))]
    #[doc(hidden)]
    pub fn validate_fields(&self, identity: &str, distinct: usize) -> Result<(), HomeBackupError> {
        nonempty(self.sandbox_id.as_str())?;
        counter(self.epoch)?;
        if self.id.as_str() != identity {
            return Err(HomeBackupError::Invalid("non-deterministic backup identity"));
        }
        nonempty(self.source.home_source_id.as_str())?;
        nonempty(self.source.home_identity.as_str())?;
        nonempty(self.source.runtime_version.as_str())?;
        nonempty(self.source.boot_id.as_str())?;
        counter(self.source.runtime_generation)?;
        counter(self.revision)?;
        counter(self.next_fence)?;
        nonempty(self.storage.snapshot_name.as_str())?;
        nonempty(self.storage.snapshot_class.as_str())?;
        if let Some(reference) = &self.storage.source_reference {
            nonempty(reference.as_str())?;
        }
        if let Some(version) = &self.custody.encryption_key_version_id {
            nonempty(version.as_str())?;
        }
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= self.custody.auth_key_ids@.len(),
                backup_named_and_counted(self, identity),
                forall|i: int| 0 <= i < index ==> backup_identifier_view((#[trigger] self.custody.auth_key_ids@[i])@),
            decreases self.custody.auth_key_ids@.len() - index,
        ))]
        while index < self.custody.auth_key_ids.len() {
            let checked_key = nonempty(self.custody.auth_key_ids[index].as_str());
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(checked_key is Ok <==> backup_identifier_view(self.custody.auth_key_ids@[index as int]@));
            }
            checked_key?;
            index += 1;
        }
        if distinct != self.custody.auth_key_ids.len() {
            return Err(HomeBackupError::Invalid("duplicate custody key identity"));
        }
        if matches!(self.storage.restore_size_bytes, Some(0)) {
            return Err(HomeBackupError::Invalid("empty restore size"));
        }
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl HomeBackup {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_capture_history_rule(self, result)))]
    #[doc(hidden)]
    pub fn validate_capture_history(&self) -> Result<(), HomeBackupError> {
        let requested = stored_timestamp(self.cut.requested_at.as_str())?;
        let expires = stored_timestamp(self.retention.expires_at.as_str())?;
        let captured = if let Some(created) = &self.cut.source_creation_time {
            let captured = stored_timestamp(created.as_str())?;
            if captured < requested {
                return Err(HomeBackupError::Invalid("capture predates request"));
            }
            Some(captured)
        } else {
            None
        };
        if let Some(ready) = &self.cut.ready_at {
            let ready = stored_timestamp(ready.as_str())?;
            let captured = captured.ok_or(HomeBackupError::Invalid("ready point lacks capture time"))?;
            if ready < captured || expires < ready || expires - ready > MAX_RETENTION_SECONDS {
                return Err(HomeBackupError::Invalid("invalid ready point or retention deadline"));
            }
        } else if expires < requested || expires - requested > MAX_RETENTION_SECONDS {
            return Err(HomeBackupError::Invalid("unbounded pending capture"));
        }
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_record_state_rule(self, result)))]
    #[doc(hidden)]
    pub fn validate_state_evidence(&self) -> Result<(), HomeBackupError> {
        if matches!(self.state, HomeBackupState::Ready)
            && (self.cut.ready_at.is_none() || self.storage.source_reference.is_none())
        {
            return Err(HomeBackupError::Invalid("completed backup lacks evidence"));
        }
        if (matches!(self.state, HomeBackupState::Failed) && self.failure.is_none())
            || (!matches!(
                self.state,
                HomeBackupState::Failed | HomeBackupState::Expiring | HomeBackupState::Deleted
            ) && self.failure.is_some())
        {
            return Err(HomeBackupError::Invalid("failure state and reason disagree"));
        }
        if !matches!(self.state, HomeBackupState::Ready) && self.restore_pins != 0 {
            return Err(HomeBackupError::Invalid("unavailable backup retains restore pins"));
        }
        if matches!(self.state, HomeBackupState::Deleted) != self.erasure.is_some() {
            return Err(HomeBackupError::Invalid("erasure receipt and state disagree"));
        }
        if let Some(erasure) = &self.erasure {
            stored_timestamp(erasure.erased_at.as_str())?;
            nonempty(erasure.receipt.as_str())?;
        }
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_identifier_rule(value, result)))]
#[doc(hidden)]
pub fn nonempty(value: &str) -> Result<(), HomeBackupError> {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return Err(HomeBackupError::Invalid("invalid identifier"));
    };
    let last = chars.next_back().unwrap_or(first);
    if first.is_whitespace() || last.is_whitespace() || value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == backup_control(scalar)))]
        |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
    ) {
        Err(HomeBackupError::Invalid("invalid identifier"))
    } else {
        Ok(())
    }
}
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_counter_rule(value, result)))]
#[doc(hidden)]
pub fn counter(value: u64) -> Result<(), HomeBackupError> {
    if value == 0 || value > i64::MAX as u64 {
        Err(HomeBackupError::Invalid("invalid counter"))
    } else {
        Ok(())
    }
}
// formal: core — Map an absent counter successor to the exhausted refusal. | backup_retention::backup_counter_successor
pub fn increment(value: u64) -> Result<u64, HomeBackupError> {
    backup_counter_successor(value).ok_or(HomeBackupError::Exhausted)
}
// formal: core — Validate the actual stored lease before comparing it with the high water. | home_backup::model::check_backup_authority
fn validate_authority(lease: &Option<HomeBackupLease>, next: u64) -> Result<(), HomeBackupError> {
    check_backup_authority(lease, next, validate_lease)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall|current: &HomeBackupLease| #[trigger] validate.requires((current,)),
    ensures backup_authority_rule(lease, next, validate, result)
))]
#[doc(hidden)]
pub fn check_backup_authority(
    lease: &Option<HomeBackupLease>,
    next: u64,
    validate: impl FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
) -> Result<(), HomeBackupError> {
    if let Some(lease) = lease {
        validate(lease)?;
        if lease.fence >= next {
            return Err(HomeBackupError::Invalid("lease exceeds fence high water"));
        }
    }
    Ok(())
}

// formal: core — Read the last-colon split and call the UUID parser at each checked stage. | home_backup::model::check_backup_lease
fn validate_lease(lease: &HomeBackupLease) -> Result<(), HomeBackupError> {
    check_backup_lease(lease, lease.holder.rsplit_once(':'), |value| {
        uuid::Uuid::parse_str(value).is_ok()
    }, |value| {
        uuid::Uuid::parse_str(value).is_ok()
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires backup_holder_split(lease.holder@, split),
        forall|value: &str| #[trigger] parse_attempt.requires((value,)),
        forall|value: &str| #[trigger] parse_token.requires((value,)),
    ensures backup_lease_rule(lease, split, parse_attempt, parse_token, result)
))]
#[doc(hidden)]
pub fn check_backup_lease(
    lease: &HomeBackupLease,
    split: Option<(&str, &str)>,
    parse_attempt: impl FnOnce(&str) -> bool,
    parse_token: impl FnOnce(&str) -> bool,
) -> Result<(), HomeBackupError> {
    let Some((deployment, attempt)) = split else {
        return Err(HomeBackupError::Invalid("invalid lease holder"));
    };
    nonempty(deployment)?;
    if !parse_attempt(attempt) {
        return Err(HomeBackupError::Invalid("invalid holder attempt"));
    }
    if !parse_token(lease.token.as_str()) {
        return Err(HomeBackupError::Invalid("invalid lease token"));
    }
    validate_lease_fields(lease.fence, lease.expires_at.as_str())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_lease_fields_rule(fence, expires_at, result)))]
#[doc(hidden)]
pub fn validate_lease_fields(fence: u64, expires_at: &str) -> Result<(), HomeBackupError> {
    counter(fence)?;
    stored_timestamp(expires_at)?;
    Ok(())
}
// formal: no decision — Carry the supplied validation reason unchanged.
fn invalid<T>(reason: &'static str) -> Result<T, HomeBackupError> {
    Err(HomeBackupError::Invalid(reason))
}
