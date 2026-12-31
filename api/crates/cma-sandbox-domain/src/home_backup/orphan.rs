//! Read-only reconciliation decisions; admission still needs durable authority.
use super::{clock_value::stored_timestamp, model::nonempty, HomeBackup, HomeBackupError, HomeBackupState};
pub use crate::backup_retention::HomeBackupOrphanDecision;
use crate::backup_retention::{orphan_disposition, OrphanCatalogStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("orphan_spec.rs");

/// Fresh, identity-verified inventory evidence. This is not a persisted record
/// or sufficient metadata to manufacture a ready catalog entry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeBackupOrphanObservation {
    pub backup_id: String,
    pub sandbox_id: String,
    pub home_source_id: String,
    pub home_identity: String,
    pub snapshot_name: String,
    pub snapshot_class: String,
    pub snapshot_generation: String,
    pub source_reference: Option<String>,
    pub creation_time: Option<String>,
    pub ready: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl HomeBackupOrphanObservation {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_observation_rule(self, now, result)))]
    pub fn validate(&self, now: &str) -> Result<(), HomeBackupError> {
        let now = stored_timestamp(now)?;
        if nonempty(self.backup_id.as_str()).is_err()
            || nonempty(self.sandbox_id.as_str()).is_err()
            || nonempty(self.home_source_id.as_str()).is_err()
            || nonempty(self.home_identity.as_str()).is_err()
            || nonempty(self.snapshot_name.as_str()).is_err()
            || nonempty(self.snapshot_class.as_str()).is_err()
            || nonempty(self.snapshot_generation.as_str()).is_err()
        {
            return Err(HomeBackupError::Invalid("invalid orphan identity"));
        }
        if let Some(reference) = &self.source_reference {
            if nonempty(reference.as_str()).is_err() {
                return Err(HomeBackupError::Invalid("invalid orphan identity"));
            }
        }
        if let Some(created) = &self.creation_time {
            if stored_timestamp(created.as_str())? > now {
                return Err(HomeBackupError::Invalid("orphan capture is in the future"));
            }
        }
        Ok(())
    }
}

/// The caller must obtain tombstone status from its authority, never infer it
/// from catalog absence. A writing adapter must repeat this decision in the
/// admission transaction, serialize with capture/erasure, and use document fences.
/// Existing deletion evidence is never converted back into a ready backup.
// formal: core — Use the actual catalogue validator and the exact inventory and tombstone inputs. | home_backup::orphan::check_backup_orphan
pub fn decide_orphan(
    observed: &HomeBackupOrphanObservation,
    catalogued: Option<&HomeBackup>,
    tombstoned: bool,
    now: &str,
) -> Result<HomeBackupOrphanDecision, HomeBackupError> {
    check_backup_orphan(observed, catalogued, catalogued.map(HomeBackup::validate), tombstoned, now)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures backup_orphan_rule(observed, catalogued, checked, tombstoned, now, result)
))]
#[doc(hidden)]
pub fn check_backup_orphan(
    observed: &HomeBackupOrphanObservation,
    catalogued: Option<&HomeBackup>,
    checked: Option<Result<(), HomeBackupError>>,
    tombstoned: bool,
    now: &str,
) -> Result<HomeBackupOrphanDecision, HomeBackupError> {
    observed.validate(now)?;
    match (catalogued, checked) {
        (None, None) => {}
        (Some(known), Some(checked)) => {
            checked?;
            if !orphan_catalog_matches(known, observed) {
                return Err(HomeBackupError::Conflict);
            }
        }
        _ => return Err(HomeBackupError::Invalid("backup check does not match the catalogued backup")),
    }
    let catalog = match catalogued {
        Some(known) if matches!(known.state, HomeBackupState::Expiring | HomeBackupState::Deleted) =>
            OrphanCatalogStatus::Deleting,
        Some(_) => OrphanCatalogStatus::Recorded,
        None => OrphanCatalogStatus::Missing,
    };
    let complete =
        observed.ready && observed.creation_time.is_some() && observed.source_reference.is_some();
    Ok(orphan_disposition(catalog, tombstoned, complete))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_catalog_rule(known, observed, result)))]
#[doc(hidden)]
pub fn orphan_catalog_matches(known: &HomeBackup, observed: &HomeBackupOrphanObservation) -> bool {
    known.id.as_str() == observed.backup_id.as_str()
        && known.sandbox_id.as_str() == observed.sandbox_id.as_str()
        && known.source.home_source_id.as_str() == observed.home_source_id.as_str()
        && known.source.home_identity.as_str() == observed.home_identity.as_str()
        && known.storage.snapshot_name.as_str() == observed.snapshot_name.as_str()
        && known.storage.snapshot_class.as_str() == observed.snapshot_class.as_str()
        && !orphan_optional_identity_differs(&known.storage.source_reference, &observed.source_reference)
        && !orphan_optional_identity_differs(&known.cut.source_creation_time, &observed.creation_time)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_optional_identity_rule(previous, observed, result)))]
#[doc(hidden)]
pub fn orphan_optional_identity_differs(previous: &Option<String>, observed: &Option<String>) -> bool {
    matches!((previous, observed), (Some(a), Some(b)) if a.as_str() != b.as_str())
}
