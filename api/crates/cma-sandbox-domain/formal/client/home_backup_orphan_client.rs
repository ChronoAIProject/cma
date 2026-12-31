use cma_sandbox_domain::home_backup::{
    timestamp, check_backup_orphan, orphan_catalog_matches, orphan_optional_identity_differs, HomeBackup,
    HomeBackupError, HomeBackupOrphanDecision, HomeBackupOrphanObservation,
};
use cma_types::clock::utc_text_result;
use vstd::prelude::*;

verus! {

/// Tie a stored text to the clock through the public parser.
fn clock_reads(text: &str, seconds: Ghost<Option<u64>>)
    requires cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(text@), seconds@),
    ensures cma_sandbox_domain::home_backup::backup_timestamp_value(text@) == match seconds@ {
        Some(time) => Ok(time),
        None => Err(HomeBackupError::Invalid("noncanonical timestamp")),
    },
{
    let _read = timestamp(text);
}

pub fn check_orphan_observation(observation: &HomeBackupOrphanObservation, invalid_time: &str)
    requires utc_text_result(invalid_time, None),
{
    clock_reads(invalid_time, Ghost(None));
    let refused = observation.validate(invalid_time);
    assert(refused == Err(HomeBackupError::Invalid("noncanonical timestamp"))); // checks orphan_observation_rule with check_orphan_observation in home_backup_cases::orphan_authority_keeps_exact_catalogue_linkage
}

pub fn check_orphan_optional_fields(a: &Option<String>, b: &Option<String>)
    requires a is Some, b is Some, a->Some_0@ != b->Some_0@,
{
    let both = orphan_optional_identity_differs(a, b);
    let missing = orphan_optional_identity_differs(a, &None);
    let same = orphan_optional_identity_differs(a, a);
    assert(both && !missing && !same); // checks orphan_optional_identity_rule with check_orphan_optional_fields in home_backup_cases::orphan_authority_keeps_exact_catalogue_linkage
}

pub fn check_orphan_catalogue_linkage(known: &HomeBackup, observed: &HomeBackupOrphanObservation) {
    let same = orphan_catalog_matches(known, observed);
    assert(same ==> known.source.home_identity@ == observed.home_identity@); // checks orphan_catalog_rule with check_orphan_catalogue_linkage in home_backup_cases::orphan_authority_keeps_exact_catalogue_linkage
    assert(same ==> known.id@ == observed.backup_id@ && known.storage.snapshot_name@ == observed.snapshot_name@);
}

pub fn check_orphan_authoritative_tombstone(
    observed: &HomeBackupOrphanObservation, known: &HomeBackup, now: &str,
) {
    let decision = check_backup_orphan(observed, None, None, true, now);
    let refused = check_backup_orphan(observed, Some(known), Some(Err(HomeBackupError::Exhausted)), true, now);
    let unchecked = check_backup_orphan(observed, Some(known), None, true, now);
    let matched = check_backup_orphan(observed, Some(known), Some(Ok(())), true, now);
    assert(decision is Ok ==> decision == Ok(HomeBackupOrphanDecision::AdmitDeletion) // checks backup_orphan_rule with check_orphan_authoritative_tombstone in home_backup_cases::orphan_authority_keeps_exact_catalogue_linkage
        && refused == Err(HomeBackupError::Exhausted)
        && unchecked == Err(HomeBackupError::Invalid("backup check does not match the catalogued backup"))
        && (matched is Ok || matched == Err(HomeBackupError::Conflict)));
    assert(decision is Err ==> refused == Err(decision->Err_0) && unchecked is Err && matched is Err);
}

}
