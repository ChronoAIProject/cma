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

    // formal: core — Validate the actual schedule and stored lease in order. | HomeBackupSchedule::validate_checked_schedule
    pub fn validate(&self) -> Result<(), HomeBackupError> {
        self.validate_checked_schedule(validate_lease)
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
        timestamp(self.next_due_at.as_str())?;
        counter(self.revision)?;
        counter(self.next_fence)?;
        if self.last_ready_at.is_some() != self.last_ready_backup_id.is_some() {
            return Err(HomeBackupError::Invalid("incomplete latest ready point"));
        }
        if let Some(ready) = &self.last_ready_at {
            timestamp(ready.as_str())?;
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
            let checked_start = timestamp(flight.started_at.as_str());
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

}

impl HomeBackup {
    // formal: core — Validate the stored backup through the checked identity, history, lifecycle and lease rules. | HomeBackup::validate_checked_backup
    pub fn validate(&self) -> Result<(), HomeBackupError> {
        self.validate_checked_backup(validate_lease)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl HomeBackup {
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        requires forall|lease: &HomeBackupLease| #[trigger] validate.requires((lease,)),
        ensures backup_record_validation_rule(self, validate, result)
    ))]
    #[doc(hidden)]
    pub fn validate_checked_backup(
        &self,
        validate: impl FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
    ) -> Result<(), HomeBackupError> {
        self.validate_backup_header()?;
        self.validate_capture_history()?;
        self.validate_state_evidence()?;
        check_backup_authority(&self.lease, self.next_fence, validate)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_record_header_rule(self, result)))]
    #[doc(hidden)]
    pub fn validate_backup_header(&self) -> Result<(), HomeBackupError> {
        nonempty(self.sandbox_id.as_str())?;
        counter(self.epoch)?;
        if !backup_identity_matches(self.id.as_str().as_bytes(), self.sandbox_id.as_str().as_bytes(), self.epoch) {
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
        if let Some(key) = &self.custody.encryption_key_version_id {
            nonempty(key.as_str())?;
        }
        validate_backup_custody_keys(&self.custody.auth_key_ids)?;
        if self.storage.restore_size_bytes == Some(0) {
            return Err(HomeBackupError::Invalid("empty restore size"));
        }
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_capture_history_rule(self, result)))]
    #[doc(hidden)]
    pub fn validate_capture_history(&self) -> Result<(), HomeBackupError> {
        let requested = timestamp(self.cut.requested_at.as_str())?;
        let expires = timestamp(self.retention.expires_at.as_str())?;
        let captured = if let Some(created) = &self.cut.source_creation_time {
            let captured = timestamp(created.as_str())?;
            if captured < requested {
                return Err(HomeBackupError::Invalid("capture predates request"));
            }
            Some(captured)
        } else {
            None
        };
        if let Some(ready) = &self.cut.ready_at {
            let ready = timestamp(ready.as_str())?;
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
            timestamp(erasure.erased_at.as_str())?;
            nonempty(erasure.receipt.as_str())?;
        }
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_custody_keys_rule(keys@, result)))]
#[doc(hidden)]
pub fn validate_backup_custody_keys(keys: &[String]) -> Result<(), HomeBackupError> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] backup_identifier_view(keys@[i]@),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        if nonempty(keys[index].as_str()).is_err() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists|i: int| 0 <= i < keys@.len() && !#[trigger] backup_identifier_view(keys@[i]@));
            }
            return Err(HomeBackupError::Invalid("invalid identifier"));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        broadcast use vstd::std_specs::hash::group_hash_axioms;
        broadcast use vstd::set::group_set_lemmas;
        use vstd::laws_eq::obeys_deep_eq;
        assert(obeys_deep_eq::<String>()) by { reveal(obeys_deep_eq); };
    }
    let mut seen = std::collections::HashSet::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(), vstd::std_specs::hash::hash_set_inv(&seen),
            vstd::laws_eq::obeys_deep_eq::<String>(),
            seen.deep_view() == backup_custody_key_views(keys@.take(index as int)).to_set(),
            backup_custody_key_unique(keys@.take(index as int)),
            forall|i: int| 0 <= i < keys@.len() ==> #[trigger] backup_identifier_view(keys@[i]@),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        let key = keys[index].as_str().to_owned();
        proof_decl! {
            let ghost before = seen;
            let ghost inserted = key;
        }
        let fresh = seen.insert(key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq(
                &before, &seen, inserted, fresh);
            assert(inserted.deep_view() == keys@[index as int]@);
        }
        if !fresh {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let prefix = backup_custody_key_views(keys@.take(index as int));
                assert(prefix.to_set().contains(keys@[index as int]@));
                assert(exists|i: int| 0 <= i < index && #[trigger] keys@[i]@ == keys@[index as int]@);
            }
            return Err(HomeBackupError::Invalid("duplicate custody key identity"));
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let i = index as int;
            let prefix = backup_custody_key_views(keys@.take(i));
            assert(keys@.take(i + 1) =~= keys@.take(i).push(keys@[i]));
            assert(backup_custody_key_views(keys@.take(i + 1)) =~= prefix.push(keys@[i]@));
            prefix.lemma_push_to_set_commute(keys@[i]@);
            assert(!prefix.to_set().contains(keys@[i]@));
            assert forall|left: int, right: int| 0 <= left < right < i + 1 implies
                #[trigger] keys@.take(i + 1)[left]@ != #[trigger] keys@.take(i + 1)[right]@ by {
                assert(keys@.take(i + 1)[left] == keys@[left]);
                assert(keys@.take(i + 1)[right] == keys@[right]);
                if right == i {
                    assert(prefix[left] == keys@[left]@);
                    assert(prefix.to_set().contains(prefix[left]));
                } else {
                    assert(keys@.take(i)[left] == keys@[left]);
                    assert(keys@.take(i)[right] == keys@[right]);
                }
            };
            assert(backup_custody_key_unique(keys@.take(i + 1)));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(keys@.take(index as int) =~= keys@);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_identity_rule(id@, sandbox@, epoch, result)))]
#[doc(hidden)]
pub fn backup_identity_matches(id: &[u8], sandbox: &[u8], epoch: u64) -> bool {
    if id.len() < 4 || sandbox.len() > id.len() - 4
        || id[0] != b'h' || id[1] != b'b' || id[2] != b'-'
    {
        return false;
    }
    let separator = 3 + sandbox.len();
    if id[separator] != b'-' {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= sandbox.len(), id.len() >= sandbox.len() + 4,
            forall|i: int| 0 <= i < index ==> #[trigger] id@[i + 3] == sandbox@[i],
        decreases sandbox.len() - index,
    ))]
    while index < sandbox.len() {
        if id[index + 3] != sandbox[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists|i: int| 0 <= i < sandbox@.len() && #[trigger] id@[i + 3] != sandbox@[i]);
            }
            return false;
        }
        index += 1;
    }
    backup_decimal_suffix(id, separator + 1, epoch)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_decimal_suffix_rule(bytes@, start, epoch, result)))]
#[doc(hidden)]
pub fn backup_decimal_suffix(bytes: &[u8], start: usize, epoch: u64) -> bool {
    if start >= bytes.len() {
        return false;
    }
    let mut end = bytes.len();
    let mut remaining = epoch;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= end <= bytes.len(), start < bytes.len(),
            (bytes@.subrange(start as int, bytes@.len() as int) == backup_decimal_encoding(epoch))
            == (bytes@.subrange(start as int, end as int) == backup_decimal_encoding(remaining)),
        decreases end - start,
    ))]
    while end > start {
        let digit = b'0' + (remaining % 10) as u8;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = bytes@.subrange(start as int, (end - 1) as int);
            let current = bytes@.subrange(start as int, end as int);
            assert(current == prefix.push(bytes@[end as int - 1])) by {
                assert(current =~= prefix.push(bytes@[end as int - 1]));
            };
            assert(backup_decimal_encoding(remaining).last() == digit);
        }
        if bytes[end - 1] != digit {
            return false;
        }
        if remaining < 10 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let current = bytes@.subrange(start as int, end as int);
                assert(backup_decimal_encoding(remaining) == seq![digit]);
                assert((current == seq![digit]) == (end == start + 1)) by {
                    if end == start + 1 {
                        assert(current =~= seq![digit]);
                    }
                };
            }
            return end == start + 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = bytes@.subrange(start as int, (end - 1) as int);
            let current = bytes@.subrange(start as int, end as int);
            let next_encoding = backup_decimal_encoding(remaining / 10);
            assert(current == prefix.push(digit));
            assert(backup_decimal_encoding(remaining) == next_encoding.push(digit));
            assert((current == backup_decimal_encoding(remaining)) == (prefix == next_encoding)) by {
                if current == backup_decimal_encoding(remaining) {
                    assert(prefix =~= next_encoding);
                }
            };
        }
        end -= 1;
        remaining /= 10;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bytes@.subrange(start as int, end as int) =~= Seq::<u8>::empty());
        assert(backup_decimal_encoding(remaining).len() > 0);
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_timestamp_rule(value, result)))]
#[doc(hidden)]
pub fn timestamp(value: &str) -> Result<u64, HomeBackupError> {
    let decoded = cma_types::seconds_from_rfc3339(value);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        backup_timestamp_decodes(value@, decoded);
    }
    decoded.ok_or(HomeBackupError::Invalid("noncanonical timestamp"))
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
    timestamp(expires_at)?;
    Ok(())
}
