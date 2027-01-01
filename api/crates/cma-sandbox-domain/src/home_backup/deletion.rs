use super::{clock_value::stored_timestamp, *};
use crate::backup_retention::{backup_claim_authority, backup_counter_successor, retention_is_due};
use cma_types::seconds_from_rfc3339;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deletion_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeBackupDeletionMode {
    Expiry,
    /// The store must also prove an erasing schedule in the claim transaction.
    Erasure,
}

/// Evidence from the independent deletion observer, after the delete request.
/// `absent` covers both the named object and its underlying retained copy.
/// This is an in-memory command; only the existing erasure receipt is persisted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeBackupDeletionObservation {
    pub snapshot_name: String,
    pub source_reference: Option<String>,
    pub absent: bool,
    pub observed_at: String,
    pub receipt: String,
}

impl HomeBackup {
    // formal: core — Validate the stored and resulting records, including UUID parsing, around the checked deletion plan. | home_backup::deletion::HomeBackup::plan_deletion_claim
    pub fn claim_deletion(
        &self,
        mode: HomeBackupDeletionMode,
        now: &str,
        lease: HomeBackupLease,
    ) -> Result<Self, HomeBackupError> {
        self.validate()?;
        let next = self.clone().plan_deletion_claim(mode, now, lease)?;
        next.validate()?;
        Ok(next)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl HomeBackup {
    /// Rule — An authorized deletion claim advances both counters and keeps the retained record.
    ///
    /// The caller validates the stored and resulting records before committing
    /// the plan under the store's deletion authority.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures home_backup_deletion_claim(&self, mode, now, &lease, &result),
    ))]
    pub fn plan_deletion_claim(
        self,
        mode: HomeBackupDeletionMode,
        now: &str,
        lease: HomeBackupLease,
    ) -> Result<Self, HomeBackupError> {
        // A tuple element can carry the closure's proof attribute in both builds.
        let (parse,) = (
            #[cfg_attr(verus_keep_ghost, verus_spec(observed: (Option<u64>) =>
                ensures observed == deletion_timestamp(text@),
            ))]
            |text: &str| seconds_from_rfc3339(text),
        );
        let at = parse(now).ok_or(HomeBackupError::Invalid("noncanonical timestamp"))?;
        let eligible = match (mode, self.state) {
            (_, HomeBackupState::Expiring) => true,
            (HomeBackupDeletionMode::Expiry, HomeBackupState::Ready | HomeBackupState::Failed) => {
                let expires = parse(self.retention.expires_at.as_str())
                    .ok_or(HomeBackupError::Invalid("noncanonical timestamp"))?;
                retention_is_due(expires, at)
            }
            (HomeBackupDeletionMode::Erasure, state) => !matches!(state, HomeBackupState::Deleted),
            _ => false,
        };
        let previous_live = match &self.lease {
            Some(previous) => match parse(previous.expires_at.as_str()) {
                Some(expires) => expires > at,
                None => false,
            },
            None => false,
        };
        if !backup_claim_authority(
            eligible,
            self.restore_pins,
            previous_live,
            self.next_fence,
            lease.fence,
        ) {
            return Err(HomeBackupError::Conflict);
        }
        let until = parse(lease.expires_at.as_str())
            .ok_or(HomeBackupError::Invalid("noncanonical timestamp"))?;
        if until <= at {
            return Err(HomeBackupError::Conflict);
        }
        let mut next = self;
        next.state = HomeBackupState::Expiring;
        next.next_fence =
            backup_counter_successor(next.next_fence).ok_or(HomeBackupError::Exhausted)?;
        next.revision =
            backup_counter_successor(next.revision).ok_or(HomeBackupError::Exhausted)?;
        next.lease = Some(lease);
        Ok(next)
    }
}

impl HomeBackup {
    // formal: core — Validate the original and planned backup around the checked deletion completion. | home_backup::deletion::HomeBackup::plan_deletion_completion
    pub fn complete_deletion(
        &self,
        observation: &HomeBackupDeletionObservation,
        now: &str,
    ) -> Result<Self, HomeBackupError> {
        self.validate()?;
        let next = self.clone().plan_deletion_completion(observation, now)?;
        next.validate()?;
        Ok(next)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl HomeBackup {
    /// Publish only the exact observed deletion receipt, preserving every other backup field.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures home_backup_deletion_completion(&self, observation, now, &result),
    ))]
    pub fn plan_deletion_completion(
        self,
        observation: &HomeBackupDeletionObservation,
        now: &str,
    ) -> Result<Self, HomeBackupError> {
        self.check_deletion_completion(observation, now)?;
        self.publish_deletion_completion(observation)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures deletion_completion_authority(self, observation, now, result),
    ))]
    fn check_deletion_completion(
        &self,
        observation: &HomeBackupDeletionObservation,
        now: &str,
    ) -> Result<(), HomeBackupError> {
        let checked_now = stored_timestamp(now);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(checked_now == backup_timestamp_value(now@));
        }
        let at = checked_now?;
        let checked_observed = stored_timestamp(observation.observed_at.as_str());
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(checked_observed == backup_timestamp_value(observation.observed_at@));
        }
        let observed = checked_observed?;
        let Some(lease) = self.lease.as_ref() else {
            return Err(HomeBackupError::Conflict);
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(self.lease is Some && *lease == self.lease->Some_0);
        }
        if !matches!(self.state, HomeBackupState::Expiring) {
            return Err(HomeBackupError::Conflict);
        }
        let checked_expiry = stored_timestamp(lease.expires_at.as_str());
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(checked_expiry == backup_timestamp_value(self.lease->Some_0.expires_at@));
        }
        let expires = checked_expiry?;
        if expires <= at || !observation.absent
            || observation.snapshot_name.as_str() != self.storage.snapshot_name.as_str()
        {
            return Err(HomeBackupError::Conflict);
        }
        let same_source = match (&self.storage.source_reference, &observation.source_reference) {
            (None, None) => true,
            (Some(stored), Some(reported)) => stored.as_str() == reported.as_str(),
            _ => false,
        };
        if !same_source || observed > at {
            return Err(HomeBackupError::Conflict);
        }
        let checked_capture = stored_timestamp(self.cut.requested_at.as_str());
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(checked_capture == backup_timestamp_value(self.cut.requested_at@));
        }
        let requested = checked_capture?;
        if observed < requested {
            return Err(HomeBackupError::Conflict);
        }
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures deletion_completion_publication(&self, observation, &result),
    ))]
    fn publish_deletion_completion(
        self,
        observation: &HomeBackupDeletionObservation,
    ) -> Result<Self, HomeBackupError> {
        let mut next = self;
        next.state = HomeBackupState::Deleted;
        next.revision =
            backup_counter_successor(next.revision).ok_or(HomeBackupError::Exhausted)?;
        next.lease = None;
        next.erasure = Some(HomeBackupErasure {
            erased_at: observation.observed_at.as_str().to_owned(),
            receipt: observation.receipt.as_str().to_owned(),
        });
        Ok(next)
    }
}
