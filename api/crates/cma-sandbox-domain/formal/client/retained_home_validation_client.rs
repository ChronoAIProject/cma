use cma_sandbox_domain::retained_home_validation::*;
use cma_types::resource_access::digest_rule;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_attachment_evidence() {
    let accepted = attachment_evidence::<u64, u8>(Ok(7));
    let refused = attachment_evidence::<u64, u8>(Err(3));
    assert(accepted == Some(7u64) && refused.is_none()); // checks attachment_evidence_rule with retained_home_validation_client::check_attachment_evidence in retained_home_validation::attachment_selection_keeps_only_successful_unreleased_evidence
}

pub fn check_restore_identifier() {
    proof { reveal_strlit("id"); reveal_strlit(""); reveal_strlit(" id"); reveal_strlit("id "); reveal_strlit("a\u{7f}b"); }
    let accepted = restore_identifier("id");
    let empty = restore_identifier("");
    let leading = restore_identifier(" id");
    let trailing = restore_identifier("id ");
    let control = restore_identifier("a\u{7f}b");
    assert(accepted && !empty && !leading && !trailing && !control); // checks restore_identifier_rule with retained_home_validation_client::check_restore_identifier in retained_home_validation::restore_guards_use_original_identifiers_generations_and_time
}

pub fn check_restore_record(good: &str, bad: &str)
    requires digest_rule(good.spec_bytes()), !digest_rule(bad.spec_bytes()),
{
    proof { reveal_strlit("id"); reveal_strlit(""); }
    let valid = restore_record_valid("id", "id", "id", "id", good, Some(0), Some(0), None, Some("id"));
    let restore = restore_record_valid("", "id", "id", "id", good, Some(0), Some(0), None, None);
    let backup = restore_record_valid("id", "", "id", "id", good, Some(0), Some(0), None, None);
    let operation = restore_record_valid("id", "id", "", "id", good, Some(0), Some(0), None, None);
    let requester = restore_record_valid("id", "id", "id", "", good, Some(0), Some(0), None, None);
    let key = restore_record_valid("id", "id", "id", "id", bad, Some(0), Some(0), None, None);
    let requested = restore_record_valid("id", "id", "id", "id", good, None, Some(0), None, None);
    let observed_at = restore_record_valid("id", "id", "id", "id", good, Some(0), None, None, None);
    let observed = restore_record_valid("id", "id", "id", "id", good, Some(0), Some(0), Some(""), None);
    let attested = restore_record_valid("id", "id", "id", "id", good, Some(0), Some(0), None, Some(""));
    assert(valid && !restore && !backup && !operation && !requester && !key && !requested && !observed_at && !observed && !attested); // checks restore_record_rule with retained_home_validation_client::check_restore_record in retained_home_validation::restore_guards_use_original_identifiers_generations_and_time
}

pub fn check_restore_receipt_header(good: &str, bad: &str)
    requires digest_rule(good.spec_bytes()), !digest_rule(bad.spec_bytes()),
{
    proof { reveal_strlit("id"); reveal_strlit(""); }
    let valid = restore_receipt_header(good, "id", 1, Some(0), Some(0));
    let digest = restore_receipt_header(bad, "id", 1, Some(0), Some(0));
    let home = restore_receipt_header(good, "", 1, Some(0), Some(0));
    let generation = restore_receipt_header(good, "id", 0, Some(0), Some(0));
    let restored = restore_receipt_header(good, "id", 1, None, Some(0));
    let completed = restore_receipt_header(good, "id", 1, Some(0), None);
    assert(valid && !digest && !home && !generation && !restored && !completed); // checks restore_receipt_header_rule with retained_home_validation_client::check_restore_receipt_header in retained_home_validation::restore_guards_use_original_identifiers_generations_and_time
}

pub fn check_restore_roster() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit(" c"); }
    let empty: [&str; 0] = [];
    let unique = ["a", "b"];
    let invalid = ["a", " c"];
    let repeated = ["a", "b", "a"];
    let no_entries = restore_roster_valid(&empty);
    let valid = restore_roster_valid(&unique);
    let bad_id = restore_roster_valid(&invalid);
    let duplicate = restore_roster_valid(&repeated);
    assert(no_entries && valid && !bad_id && !duplicate); // checks restore_roster_rule with retained_home_validation_client::check_restore_roster in retained_home_validation::restore_rosters_refuse_duplicate_and_overlapping_identities
}

pub fn check_restore_coverage_disjoint() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("c"); }
    let covered = ["a", "b"];
    let distinct = ["c"];
    let overlapping = ["c", "b"];
    let accepted = restore_coverage_disjoint(&covered, &distinct);
    let refused = restore_coverage_disjoint(&covered, &overlapping);
    assert(accepted && !refused); // checks restore_disjoint_rule with retained_home_validation_client::check_restore_coverage_disjoint in retained_home_validation::restore_rosters_refuse_duplicate_and_overlapping_identities
}

pub fn check_superseded_home_header() {
    proof { reveal_strlit("restore"); reveal_strlit(""); }
    let valid = superseded_home_header("restore", 2, 2, Some(0));
    let id = superseded_home_header("", 2, 2, Some(0));
    let zero = superseded_home_header("restore", 0, 2, Some(0));
    let future = superseded_home_header("restore", 3, 2, Some(0));
    let time = superseded_home_header("restore", 2, 2, None);
    assert(valid && !id && !zero && !future && !time); // checks superseded_home_header_rule with retained_home_validation_client::check_superseded_home_header in retained_home_validation::superseded_homes_keep_identity_storage_and_history
}

pub fn check_superseded_home_authority() {
    proof { reveal_strlit("old"); reveal_strlit("new"); reveal_strlit("scope"); reveal_strlit("reference"); reveal_strlit("version"); }
    let old = (Some("scope"), "reference", "version");
    let none: [&str; 0] = [];
    let earlier = ["new", "old"];
    let exact = superseded_home_authority("old", "old", old, None, &none);
    let wrong_id = superseded_home_authority("old", "new", old, None, &none);
    let reused = superseded_home_authority("old", "old", old, Some(old), &none);
    let other_scope = superseded_home_authority("old", "old", old, Some((None, "reference", "version")), &none);
    let other_reference = superseded_home_authority("old", "old", old, Some((Some("scope"), "new", "version")), &none);
    let other_generation = superseded_home_authority("old", "old", old, Some((Some("scope"), "reference", "new")), &none);
    let duplicate = superseded_home_authority("old", "old", old, None, &earlier);
    assert(exact && !wrong_id && !reused && other_scope && other_reference && other_generation && !duplicate); // checks superseded_home_authority_rule with retained_home_validation_client::check_superseded_home_authority in retained_home_validation::superseded_homes_keep_identity_storage_and_history
}

}
