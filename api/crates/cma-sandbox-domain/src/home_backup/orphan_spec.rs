use super::model::backup_timestamp_value;
use crate::backup_retention::orphan_disposition_rule;

verus! {

pub open spec fn orphan_identifier(value: Seq<char>) -> bool {
    value.len() > 0 && !value[0].is_whitespace() && !value.last().is_whitespace()
        && !(exists|i: int| 0 <= i < value.len() && super::model::backup_control(#[trigger] value[i]))
}

pub open spec fn orphan_observation_rule(
    observed: &HomeBackupOrphanObservation, now: &str, result: Result<(), HomeBackupError>,
) -> bool {
    let identity = orphan_identifier(observed.backup_id@) && orphan_identifier(observed.sandbox_id@)
        && orphan_identifier(observed.home_source_id@) && orphan_identifier(observed.home_identity@)
        && orphan_identifier(observed.snapshot_name@) && orphan_identifier(observed.snapshot_class@)
        && orphan_identifier(observed.snapshot_generation@)
        && (observed.source_reference is None || orphan_identifier(observed.source_reference->Some_0@));
    match backup_timestamp_value(now@) {
        Err(error) => result == Err(error),
        Ok(_) if !identity => result == Err(HomeBackupError::Invalid("invalid orphan identity")),
        Ok(at) => match observed.creation_time {
            None => result == Ok(()),
            Some(creation) => match backup_timestamp_value(creation@) {
                Err(error) => result == Err(error),
                Ok(time) if time > at => result == Err(HomeBackupError::Invalid("orphan capture is in the future")),
                Ok(_) => result == Ok(()),
            },
        },
    }
}

pub open spec fn orphan_optional_identity_rule(
    left: &Option<String>, right: &Option<String>, result: bool,
) -> bool {
    result == (left is Some && right is Some && left->Some_0@ != right->Some_0@)
}

pub open spec fn orphan_catalog_rule(
    known: &HomeBackup, observed: &HomeBackupOrphanObservation, result: bool,
) -> bool {
    result == (
        known.id@ == observed.backup_id@ && known.sandbox_id@ == observed.sandbox_id@
            && known.source.home_source_id@ == observed.home_source_id@
            && known.source.home_identity@ == observed.home_identity@
            && known.storage.snapshot_name@ == observed.snapshot_name@
            && known.storage.snapshot_class@ == observed.snapshot_class@
            && (known.storage.source_reference is None || observed.source_reference is None
                || known.storage.source_reference->Some_0@ == observed.source_reference->Some_0@)
            && (known.cut.source_creation_time is None || observed.creation_time is None
                || known.cut.source_creation_time->Some_0@ == observed.creation_time->Some_0@)
    )
}

pub open spec fn orphan_catalog_status(catalogued: Option<&HomeBackup>) -> OrphanCatalogStatus {
    match catalogued {
        Some(known) if known.state is Expiring || known.state is Deleted => OrphanCatalogStatus::Deleting,
        Some(_) => OrphanCatalogStatus::Recorded,
        None => OrphanCatalogStatus::Missing,
    }
}

/// A catalogued backup comes with the result of its own check. Any other pairing is refused.
pub open spec fn backup_orphan_rule(
    observed: &HomeBackupOrphanObservation, catalogued: Option<&HomeBackup>,
    checked: Option<Result<(), HomeBackupError>>, tombstoned: bool, now: &str,
    result: Result<HomeBackupOrphanDecision, HomeBackupError>,
) -> bool {
    let catalog = orphan_catalog_status(catalogued);
    let complete = observed.ready && observed.creation_time is Some && observed.source_reference is Some;
    let accepted = result is Ok && orphan_disposition_rule(catalog, tombstoned, complete, result->Ok_0);
    exists|observation: Result<(), HomeBackupError>| #[trigger] orphan_observation_rule(observed, now, observation)
        && match observation {
            Err(error) => result == Err(error),
            Ok(()) => match (catalogued, checked) {
                (None, None) => accepted,
                (Some(_), Some(Err(error))) => result == Err(error),
                (Some(known), Some(Ok(()))) => if orphan_catalog_rule(known, observed, true) {
                    accepted
                } else {
                    result == Err(HomeBackupError::Conflict)
                },
                _ => result == Err(HomeBackupError::Invalid("backup check does not match the catalogued backup")),
            },
        }
}

}
