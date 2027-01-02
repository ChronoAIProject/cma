use cma_sandbox_domain::{
    SandboxModelError,
    runtime_binding::RuntimeBinding,
    sandbox_service_rosters::{grants::*, scope::*, *},
};
use cma_types::ServiceId;

const NOW: &str = "2026-09-05T00:00:00Z";
const LATER: &str = "2026-09-06T00:00:00Z";

fn names(values: &[&str]) -> Vec<ServiceId> {
    values.iter().map(|name| ServiceId::new(*name)).collect()
}

#[test]
fn service_rosters_use_exact_membership_and_order() {
    let ordered = names(&["a", "aa", "z", "é"]);
    assert!(service_roster_ordered(&ordered));
    assert!(service_roster_ordered(&[]));
    assert!(!service_roster_ordered(&names(&["a", "a"])));
    assert!(!service_roster_ordered(&names(&["é", "z"])));
    assert!(!service_roster_ordered(&names(&["aa", "a"])));
    assert!(service_roster_contains(&ordered, "aa"));
    assert!(service_roster_contains(&ordered, "é"));
    assert!(!service_roster_contains(&ordered, "e"));
    assert!(!service_roster_contains(&ordered, "A"));
    assert!(!service_roster_contains(&[], "a"));
}

#[test]
fn legacy_grants_bind_original_scope_and_history() {
    let reaches = names(&["baseline", "baseline"]);
    let first = names(&["calendar", "z", "é"]);
    let second = names(&["mail", "repository"]);
    let parent = LegacyServiceParent {
        owner: "owner",
        created: NOW,
        updated: LATER,
        reserved: 5,
        reaches: &reaches,
    };
    let early = StoredServiceGrant {
        author: "owner",
        authorized_at: NOW,
        services: &first,
        floor: 1,
    };
    let later = StoredServiceGrant {
        author: "owner",
        authorized_at: LATER,
        services: &second,
        floor: 2,
    };
    let error = SandboxModelError::invalid_value("sandbox.service_access");
    assert_eq!(
        validate_legacy_service_grants(parent, &[early, later]),
        Ok(())
    );
    assert!(earlier_grant_contains(&[early], "é"));
    assert!(!earlier_grant_contains(&[early], "mail"));
    assert!(legacy_grant_roster_valid(&reaches, &[early], &second));
    for invalid in [
        names(&["baseline"]),
        names(&["calendar"]),
        names(&["é"]),
        names(&["mail", "mail"]),
        names(&["repository", "mail"]),
        names(&[" mail"]),
        names(&["mail\0"]),
    ] {
        assert!(!legacy_grant_roster_valid(&reaches, &[early], &invalid));
        assert_eq!(
            validate_legacy_service_grants(
                parent,
                &[
                    early,
                    StoredServiceGrant {
                        services: &invalid,
                        ..later
                    }
                ]
            ),
            Err(error.clone())
        );
    }
    for invalid in [
        StoredServiceGrant {
            author: "other",
            ..later
        },
        StoredServiceGrant {
            authorized_at: "invalid",
            ..later
        },
        StoredServiceGrant { floor: 1, ..later },
        StoredServiceGrant { floor: 6, ..later },
    ] {
        assert_eq!(
            validate_legacy_service_grants(parent, &[early, invalid]),
            Err(error.clone())
        );
    }
    let capped: Vec<_> = (0..32)
        .map(|at| ServiceId::new(format!("service-{at:02}")))
        .collect();
    let capped = StoredServiceGrant {
        services: &capped,
        ..early
    };
    assert_eq!(validate_legacy_service_grants(parent, &[capped]), Ok(()));
    assert_eq!(
        validate_legacy_service_grants(parent, &[capped, later]),
        Err(error.clone())
    );
    let corrupt_parent = LegacyServiceParent {
        created: "invalid",
        updated: "invalid",
        ..parent
    };
    assert_eq!(validate_legacy_service_grants(corrupt_parent, &[]), Ok(()));
    assert_eq!(
        validate_legacy_service_grants(corrupt_parent, &[early]),
        Err(error)
    );
}

#[test]
fn revised_service_scope_checks_the_exact_retained_fields() {
    let names_current = names(&["baseline", "repository"]);
    let historical = names(&[" ", "old service", "é"]);
    let runtime = RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "version".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    };
    let parent = ServiceScopeParent {
        managed: true,
        owner: "owner",
        created: NOW,
        updated: LATER,
        reserved: 3,
        last_grant: Some(2),
    };
    let connection = ScopeConnection {
        service: "repository",
        identifier: b"connection_1",
    };
    let current = StoredServiceScope {
        revision: 1,
        services: &names_current,
        connection: Some(connection),
        author: "owner",
        authorized_at: LATER,
        floor: 3,
        runtime: &runtime,
        bound_at: &runtime.bound_at,
        runtime_services: &historical,
    };
    let error = SandboxModelError::invalid_value("sandbox.service_scope");
    assert_eq!(
        validate_revised_service_scope(parent, Some(current)),
        Ok(())
    );
    assert_eq!(
        validate_revised_service_scope(
            ServiceScopeParent {
                managed: false,
                created: "invalid",
                ..parent
            },
            None
        ),
        Ok(())
    );
    assert!(scope_connection_valid(&names_current, None));
    assert!(scope_connection_valid(&names_current, Some(connection)));
    assert!(!scope_connection_valid(
        &names_current,
        Some(ScopeConnection {
            service: "missing",
            ..connection
        })
    ));
    assert!(!scope_connection_valid(
        &names_current,
        Some(ScopeConnection {
            identifier: b"invalid/id",
            ..connection
        })
    ));
    assert!(scope_runtime_services_valid(&[]));
    assert!(scope_runtime_services_valid(&historical));
    assert!(!scope_runtime_services_valid(&names(&["old\0"])));
    let maximum: Vec<_> = (0..32)
        .map(|at| ServiceId::new(format!("service-{at:02}")))
        .collect();
    assert!(scope_service_names(&maximum));
    assert!(scope_service_names(&[ServiceId::new("a".repeat(128))]));
    assert!(!scope_service_names(&[ServiceId::new("a".repeat(129))]));
    let invalid = names(&["é"]);
    assert!(!scope_service_names(&invalid));
    assert!(!scope_service_names(&[]));
    for changed in [
        StoredServiceScope {
            services: &invalid,
            ..current
        },
        StoredServiceScope {
            revision: 0,
            ..current
        },
        StoredServiceScope {
            bound_at: LATER,
            ..current
        },
        StoredServiceScope {
            floor: 2,
            ..current
        },
        StoredServiceScope {
            floor: 4,
            ..current
        },
        StoredServiceScope {
            authorized_at: "invalid",
            ..current
        },
        StoredServiceScope {
            author: "other",
            ..current
        },
        StoredServiceScope {
            connection: Some(ScopeConnection {
                service: "other",
                ..connection
            }),
            ..current
        },
    ] {
        assert_eq!(
            validate_revised_service_scope(parent, Some(changed)),
            Err(error.clone())
        );
    }
    let no_generation = RuntimeBinding {
        provision_generation: None,
        ..runtime.clone()
    };
    assert_eq!(
        validate_revised_service_scope(
            parent,
            Some(StoredServiceScope {
                runtime: &no_generation,
                ..current
            })
        ),
        Err(error)
    );
}
