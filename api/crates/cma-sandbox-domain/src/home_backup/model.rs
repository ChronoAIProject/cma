use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::backup_retention::backup_counter_successor;

const MAX_RETENTION_SECONDS: u64 = 30 * 24 * 60 * 60;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeBackupInFlight {
    pub backup_id: String,
    pub phase: HomeBackupPhase,
    pub started_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
    pub fn retiring(&self) -> Result<Self, HomeBackupError> {
        self.validate()?;
        if self.state == HomeBackupScheduleState::Retiring {
            return Ok(self.clone());
        }
        if self.state != HomeBackupScheduleState::Active {
            return Err(HomeBackupError::Conflict);
        }
        let mut next = self.clone();
        next.state = HomeBackupScheduleState::Retiring;
        next.next_fence = increment(self.next_fence)?;
        next.revision = increment(self.revision)?;
        next.validate()?;
        Ok(next)
    }

    pub fn validate(&self) -> Result<(), HomeBackupError> {
        nonempty(&self.id)?;
        nonempty(&self.home.mode)?;
        nonempty(&self.home.home_source_id)?;
        nonempty(&self.home.home_identity)?;
        if let Some(reference) = &self.home.source_reference {
            nonempty(reference)?;
        }
        timestamp(&self.next_due_at)?;
        counter(self.revision)?;
        counter(self.next_fence)?;
        if self.last_ready_at.is_some() != self.last_ready_backup_id.is_some() {
            return invalid("incomplete latest ready point");
        }
        if let Some(ready) = &self.last_ready_at {
            timestamp(ready)?;
        }
        if let Some(id) = &self.last_ready_backup_id {
            nonempty(id)?;
        }
        validate_authority(self.lease.as_ref(), self.next_fence)?;
        if let Some(flight) = &self.in_flight {
            nonempty(&flight.backup_id)?;
            timestamp(&flight.started_at)?;
        }
        if self.state == HomeBackupScheduleState::Closed
            && (self.lease.is_some() || self.in_flight.is_some())
        {
            return invalid("closed schedule retains capture authority");
        }
        Ok(())
    }

    pub fn claim(&mut self, now: &str, lease: HomeBackupLease) -> Result<(), HomeBackupError> {
        self.validate()?;
        let at = timestamp(now)?;
        if self.state != HomeBackupScheduleState::Active
            || timestamp(&self.next_due_at)? > at
            || self
                .lease
                .as_ref()
                .is_some_and(|value| timestamp(&value.expires_at).is_ok_and(|expires| expires > at))
        {
            return Err(HomeBackupError::Conflict);
        }
        validate_lease(&lease)?;
        if timestamp(&lease.expires_at)? <= at || lease.fence != self.next_fence {
            return Err(HomeBackupError::Conflict);
        }
        let next_fence = increment(self.next_fence)?;
        let revision = increment(self.revision)?;
        self.next_fence = next_fence;
        self.revision = revision;
        self.lease = Some(lease);
        self.validate()
    }
}

impl HomeBackup {
    pub fn validate(&self) -> Result<(), HomeBackupError> {
        nonempty(&self.sandbox_id)?;
        counter(self.epoch)?;
        if self.id != format!("hb-{}-{}", self.sandbox_id, self.epoch) {
            return invalid("non-deterministic backup identity");
        }
        nonempty(&self.source.home_source_id)?;
        nonempty(&self.source.home_identity)?;
        nonempty(&self.source.runtime_version)?;
        nonempty(&self.source.boot_id)?;
        counter(self.source.runtime_generation)?;
        counter(self.revision)?;
        counter(self.next_fence)?;
        nonempty(&self.storage.snapshot_name)?;
        nonempty(&self.storage.snapshot_class)?;
        for reference in [
            &self.storage.source_reference,
            &self.custody.encryption_key_version_id,
        ]
        .into_iter()
        .flatten()
        {
            nonempty(reference)?;
        }
        for id in &self.custody.auth_key_ids {
            nonempty(id)?;
        }
        if self
            .custody
            .auth_key_ids
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != self.custody.auth_key_ids.len()
        {
            return invalid("duplicate custody key identity");
        }
        if self.storage.restore_size_bytes == Some(0) {
            return invalid("empty restore size");
        }
        let requested = timestamp(&self.cut.requested_at)?;
        let expires = timestamp(&self.retention.expires_at)?;
        if let Some(created) = &self.cut.source_creation_time {
            if timestamp(created)? < requested {
                return invalid("capture predates request");
            }
        }
        if let Some(ready) = &self.cut.ready_at {
            let ready = timestamp(ready)?;
            let captured = self
                .cut
                .source_creation_time
                .as_ref()
                .ok_or(HomeBackupError::Invalid("ready point lacks capture time"))?;
            if ready < timestamp(captured)?
                || expires < ready
                || expires - ready > MAX_RETENTION_SECONDS
            {
                return invalid("invalid ready point or retention deadline");
            }
        } else if expires < requested || expires - requested > MAX_RETENTION_SECONDS {
            return invalid("unbounded pending capture");
        }
        if self.state == HomeBackupState::Ready
            && (self.cut.ready_at.is_none() || self.storage.source_reference.is_none())
        {
            return invalid("completed backup lacks evidence");
        }
        if (self.state == HomeBackupState::Failed && self.failure.is_none())
            || (!matches!(
                self.state,
                HomeBackupState::Failed | HomeBackupState::Expiring | HomeBackupState::Deleted
            ) && self.failure.is_some())
        {
            return invalid("failure state and reason disagree");
        }
        if self.state != HomeBackupState::Ready && self.restore_pins != 0 {
            return invalid("unavailable backup retains restore pins");
        }
        if (self.state == HomeBackupState::Deleted) != self.erasure.is_some() {
            return invalid("erasure receipt and state disagree");
        }
        if let Some(erasure) = &self.erasure {
            timestamp(&erasure.erased_at)?;
            nonempty(&erasure.receipt)?;
        }
        validate_authority(self.lease.as_ref(), self.next_fence)
    }
}

pub(super) fn timestamp(value: &str) -> Result<u64, HomeBackupError> {
    cma_types::seconds_from_rfc3339(value).ok_or(HomeBackupError::Invalid("noncanonical timestamp"))
}
fn nonempty(value: &str) -> Result<(), HomeBackupError> {
    if value.is_empty() || value.trim() != value || value.chars().any(char::is_control) {
        invalid("invalid identifier")
    } else {
        Ok(())
    }
}
fn counter(value: u64) -> Result<(), HomeBackupError> {
    if value == 0 || value > i64::MAX as u64 {
        invalid("invalid counter")
    } else {
        Ok(())
    }
}
// formal: core — Map an absent counter successor to the exhausted refusal. | backup_retention::backup_counter_successor
pub fn increment(value: u64) -> Result<u64, HomeBackupError> {
    backup_counter_successor(value).ok_or(HomeBackupError::Exhausted)
}
fn validate_authority(lease: Option<&HomeBackupLease>, next: u64) -> Result<(), HomeBackupError> {
    if let Some(lease) = lease {
        validate_lease(lease)?;
        if lease.fence >= next {
            return invalid("lease exceeds fence high water");
        }
    }
    Ok(())
}
fn validate_lease(lease: &HomeBackupLease) -> Result<(), HomeBackupError> {
    let (deployment, attempt) = lease
        .holder
        .rsplit_once(':')
        .ok_or(HomeBackupError::Invalid("invalid lease holder"))?;
    nonempty(deployment)?;
    uuid::Uuid::parse_str(attempt)
        .map_err(|_| HomeBackupError::Invalid("invalid holder attempt"))?;
    uuid::Uuid::parse_str(&lease.token)
        .map_err(|_| HomeBackupError::Invalid("invalid lease token"))?;
    counter(lease.fence)?;
    timestamp(&lease.expires_at)?;
    Ok(())
}
fn invalid<T>(reason: &'static str) -> Result<T, HomeBackupError> {
    Err(HomeBackupError::Invalid(reason))
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupSchedule { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupSchedule { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupScheduleState { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupScheduleState { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupLease { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupLease { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackup { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackup { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupSource { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupSource { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupCut { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupCut { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupStorage { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupStorage { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupCustody { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupCustody { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupRetention { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupRetention { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupState { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupState { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupErasure { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupErasure { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupRetentionClass { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupRetentionClass { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeBackupFailure { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeBackupFailure { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for HomeBackupError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for HomeBackupError {}
