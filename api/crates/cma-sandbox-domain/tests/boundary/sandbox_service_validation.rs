use cma_sandbox_domain::sandbox_service_validation::*;

const EPOCH: &str = "1970-01-01T00:00:00Z";
const NEXT: &str = "1970-01-01T00:00:01Z";

fn grant<'a>(author: &'a str, stamp: &'a str, floor: u64, count: usize) -> ServiceGrant<'a> {
    ServiceGrant {
        owner: "owner",
        author,
        authorized_at: stamp,
        previous_at: 0,
        updated_at: 1,
        count,
        floor,
        previous_floor: 1,
        reserved: 2,
    }
}

#[test]
fn sandbox_service_grant_checks_authority_time_and_total() {
    assert_eq!(sandbox_service_grant(grant("owner", EPOCH, 2, 1)), Ok(0));
    assert_eq!(sandbox_service_grant(grant("owner", NEXT, 2, 1)), Ok(1));
    for rejected in [
        grant("other", NEXT, 2, 1),
        grant("owner", "", 2, 1),
        grant("owner", NEXT, 1, 1),
        grant("owner", NEXT, 3, 1),
        grant("owner", NEXT, 2, 0),
    ] {
        assert_eq!(sandbox_service_grant(rejected), Err(()));
    }
    assert_eq!(sandbox_service_count(30, 2), Some(32));
    assert_eq!(sandbox_service_count(30, 3), None);
    assert_eq!(sandbox_service_count(usize::MAX, 1), None);
}

#[test]
fn sandbox_service_names_keep_both_historical_grammars() {
    assert!(!sandbox_additional_service(" service "));
    assert!(sandbox_runtime_service(" service "));
    assert!(sandbox_additional_service(&"é".repeat(128)));
    assert!(!sandbox_additional_service(&"é".repeat(129)));
    assert!(sandbox_runtime_service(&"é".repeat(256)));
    assert!(!sandbox_runtime_service(&"é".repeat(257)));
    assert!(!sandbox_runtime_service("has\u{85}control"));
    assert!(sandbox_service_pair("a", "ab"));
    assert!(sandbox_service_pair("z", "é"));
    assert!(!sandbox_service_pair("ab", "a"));
    assert!(!sandbox_service_pair("same", "same"));
}

#[test]
fn sandbox_service_scope_binds_owner_time_and_generation() {
    assert!(sandbox_service_scope_identity(true, 1, "owner", "owner"));
    assert!(!sandbox_service_scope_identity(false, 1, "owner", "owner"));
    assert!(!sandbox_service_scope_identity(true, 0, "owner", "owner"));
    assert!(!sandbox_service_scope_identity(true, 1, "owner", "other"));
    assert!(sandbox_service_scope_stamps(EPOCH, EPOCH, EPOCH, EPOCH));
    assert!(sandbox_service_scope_stamps(EPOCH, NEXT, EPOCH, NEXT));
    assert!(!sandbox_service_scope_stamps(NEXT, EPOCH, EPOCH, NEXT));
    assert!(!sandbox_service_scope_stamps(EPOCH, EPOCH, NEXT, NEXT));
    assert!(!sandbox_service_scope_stamps(EPOCH, NEXT, EPOCH, EPOCH));
    assert!(!sandbox_service_scope_stamps(EPOCH, "", EPOCH, NEXT));
    assert!(sandbox_service_scope_floor(2, 2, Some(1)));
    assert!(!sandbox_service_scope_floor(2, 2, Some(2)));
    assert!(!sandbox_service_scope_floor(0, 2, None));
    assert!(!sandbox_service_scope_floor(3, 2, None));
}
