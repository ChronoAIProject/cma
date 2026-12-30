use cma_documents::rules::mongo_write::{write_failure, WriteFailure};
use cma_documents::rules::reclamation_checks::*;
use cma_documents::rules::{DocumentError::*, ScanLane, SourceState};
use std::cmp::Ordering;

#[test]
fn reclamation_lease_boundary() {
    let holder = decoded_field(true, Some("worker"));
    let time = decoded_field(true, Some(17));
    let missing = decoded_field(false, None);
    let malformed = decoded_field(true, None);
    assert_eq!(
        authority_lease(holder, time),
        Ok(Some(LeaseFields {
            holder: "worker",
            until: 17
        }))
    );
    assert_eq!(authority_lease(DecodedField::Missing, missing), Ok(None));
    assert_eq!(authority_lease(holder, missing), Err(Corrupt));
    assert_eq!(authority_lease(DecodedField::Missing, time), Err(Corrupt));
    assert_eq!(authority_lease(holder, malformed), Err(Corrupt));
}

#[test]
fn reclamation_binding_boundary() {
    let installed = Some(7u32);
    assert_eq!(
        binding_namespace(true, installed, false, Some("the-namespace")),
        Ok(Some((7, "the-namespace")))
    );
    assert_eq!(
        binding_namespace(false, installed, true, Some("the-namespace")),
        Ok(Some((7, "the-namespace")))
    );
    assert_eq!(
        binding_namespace(false, installed, true, None),
        Err(Unavailable)
    );
    assert_eq!(
        binding_namespace::<u32>(true, None, false, Some("the-namespace")),
        Err(Unavailable)
    );
    assert_eq!(binding_namespace(false, installed, false, None), Ok(None));
}

#[test]
fn reclamation_cursor_boundary() {
    assert_eq!(cursor_field(DecodedField::Value(7u64)), Ok(Some(7)));
    assert_eq!(cursor_field::<u64>(DecodedField::Missing), Ok(None));
    assert_eq!(cursor_field::<u64>(DecodedField::Malformed), Err(Corrupt));
    assert_eq!(
        reclamation_cursor(
            ScanLane::Effect,
            Ok(false),
            CursorKey::Other,
            DecodedField::Malformed
        ),
        Err(Unavailable)
    );
    assert_eq!(
        reclamation_cursor(
            ScanLane::Effect,
            Err(Conflict),
            CursorKey::Null,
            DecodedField::Missing
        ),
        Err(Conflict)
    );
    assert_eq!(
        reclamation_cursor(
            ScanLane::Effect,
            Ok(true),
            CursorKey::Other,
            DecodedField::Missing
        ),
        Err(Corrupt)
    );
    assert_eq!(
        reclamation_cursor(
            ScanLane::Effect,
            Ok(true),
            CursorKey::Null,
            DecodedField::Value(8)
        ),
        Ok((None, 8))
    );
    assert_eq!(
        reclamation_cursor(
            ScanLane::Discovery,
            Ok(true),
            CursorKey::Missing,
            DecodedField::Missing
        ),
        Ok((None, 0))
    );
    assert_eq!(
        reclamation_cursor(
            ScanLane::Discovery,
            Ok(true),
            CursorKey::Text("object:one".into()),
            DecodedField::Value(2)
        ),
        Ok((Some("object:one".into()), 2))
    );
    assert_eq!(
        reclamation_cursor(
            ScanLane::Effect,
            Ok(true),
            CursorKey::Text("object:one".into()),
            DecodedField::Value(2)
        ),
        Err(Corrupt)
    );
    assert_eq!(
        reclamation_cursor(
            ScanLane::Effect,
            Ok(true),
            CursorKey::Null,
            DecodedField::Value(-1)
        ),
        Err(Corrupt)
    );
}

#[test]
fn reclamation_maturity_boundary() {
    assert!(namespace_mature(11, 3_600_011));
    assert!(!namespace_mature(12, 3_600_011));
    assert!(namespace_mature(i64::MIN, i64::MIN));
}

#[test]
fn reclamation_attempt_boundary() {
    let plan = reclamation_attempt_plan();
    assert_eq!(plan.attempts, [0, 1, 2, 3, 4]);
    assert_eq!(plan.exhausted, Unavailable);
    assert_eq!(
        write_failure(WriteFailure::Driver {
            confirmed_retry: true
        }),
        Ok(())
    );
    assert_eq!(
        write_failure(WriteFailure::Driver {
            confirmed_retry: false
        }),
        Err(Unavailable)
    );
    assert_eq!(write_failure(WriteFailure::Domain(Conflict)), Err(Conflict));
}

#[test]
fn reclamation_claim_boundary() {
    assert!(terminal_lookup(SourceState::Published, false));
    assert!(!terminal_lookup(SourceState::Published, true));
    assert!(!terminal_lookup(SourceState::Reserved, false));
    assert_eq!(
        legacy_reclamation_claim(true, Some(true), 12, 3_600_012),
        Ok(Some(LegacyClaim {
            marker_present: true,
            mature_before: 12
        }))
    );
    assert_eq!(
        legacy_reclamation_claim(true, None, 13, 3_600_012),
        Ok(None)
    );
    assert_eq!(
        legacy_reclamation_claim(true, None, 12, 3_600_012),
        Ok(Some(LegacyClaim {
            marker_present: false,
            mature_before: 12
        }))
    );
    assert_eq!(
        legacy_reclamation_claim(true, Some(false), 13, 3_600_012),
        Err(Corrupt)
    );
    assert_eq!(
        legacy_reclamation_claim(false, Some(false), 12, 3_600_012),
        Ok(None)
    );
}

#[test]
fn reclamation_effect_boundary() {
    assert!(before_retry(Ordering::Less));
    assert!(!before_retry(Ordering::Equal));
    assert!(!before_retry(Ordering::Greater));
    let page = reclamation_effect_page(Ok(true)).unwrap().unwrap();
    assert!(matches!(page.lane, ScanLane::Effect));
    assert_eq!(page.limit, 4);
    assert!(reclamation_effect_page(Ok(false)).unwrap().is_none());
    assert!(matches!(
        reclamation_effect_page(Err(Unavailable)),
        Err(Unavailable)
    ));
    assert_eq!(
        reclamation_effect_entry("last", Ok(()), Ordering::Less),
        Ok(("last", false))
    );
    assert_eq!(
        reclamation_effect_entry("last", Ok(()), Ordering::Equal),
        Ok(("last", true))
    );
    assert_eq!(
        reclamation_effect_entry("last", Err(Conflict), Ordering::Greater),
        Err(Conflict)
    );
}
