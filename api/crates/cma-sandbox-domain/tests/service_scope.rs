//! Which service scope a Sandbox holds, and what a change by its owner gives.
use cma_sandbox_domain::credential::SandboxServiceScopeRevision;
use cma_sandbox_domain::credential_records::ServiceConnectionSelection;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::sandbox::service_scope::rules::{
    ascending_services, connection_in_scope, exact_service_list, runtime_service_names_valid,
    scope_change_admitted, scope_connection, scope_plan, service_scope_valid, ScopeHolder,
    ScopeRequest,
};
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::{ServiceId, SubjectId};

mod sandbox_support;
use sandbox_support::{sandbox, UPDATED};

const LATER: &str = "2026-01-02T03:04:06Z";

fn services(names: &[&str]) -> Vec<ServiceId> {
    names.iter().map(|name| ServiceId::new(*name)).collect()
}

fn connection(service: &str, id: &str) -> ServiceConnectionSelection {
    ServiceConnectionSelection {
        service: ServiceId::new(service),
        connection_id: id.into(),
    }
}

#[test]
fn service_names_are_in_byte_order() {
    for ordered in [
        &[][..],
        &["a"],
        &["a", "b"],
        &["Z", "a"],
        &["a", "a-b", "aa"],
        &["z", "é"],
    ] {
        assert!(ascending_services(&services(ordered)), "{ordered:?}");
        let sorted = services(ordered);
        assert!(sorted.windows(2).all(|pair| pair[0] < pair[1]));
    }
    for refused in [
        &["a", "a"][..],
        &["b", "a"],
        &["a", "Z"],
        &["a", "b", "b"],
        &["a", "c", "b"],
    ] {
        assert!(!ascending_services(&services(refused)), "{refused:?}");
    }
}

#[test]
fn the_environment_of_a_runtime_has_plain_names() {
    let longest = "é".repeat(256);
    for valid in [&[][..], &["a"], &["with space", "/"], &[longest.as_str()]] {
        assert!(runtime_service_names_valid(&services(valid)), "{valid:?}");
    }
    let too_long = longest.clone() + "x";
    for refused in ["", "\n", "a\u{7f}", "a\u{85}", too_long.as_str()] {
        assert!(!runtime_service_names_valid(&services(&["a", refused])));
    }
}

#[test]
fn a_connection_serves_a_listed_service() {
    let list = services(&["api", "web"]);
    assert!(connection_in_scope(None, &[]));
    let longest = "c".repeat(128);
    assert!(connection_in_scope(
        Some(&connection("web", &longest)),
        &list
    ));
    for refused in [
        connection("db", "main"),
        connection("we", "main"),
        connection("web", ""),
        connection("web", "a b"),
        connection("web", &(longest + "c")),
    ] {
        assert!(!connection_in_scope(Some(&refused), &list), "{refused:?}");
        assert!(!refused.matches_scope(&list));
    }
}

fn scope() -> SandboxServiceScopeRevision {
    SandboxServiceScopeRevision {
        revision: 1,
        services: services(&["api", "web"]),
        connection: Some(connection("web", "main")),
        authorized_by: SubjectId("owner-a".into()),
        authorized_at: UPDATED.into(),
        credential_generation_floor: 3,
        runtime: RuntimeBinding {
            runtime_id: "runtime-a".into(),
            runtime_version: "image-1".into(),
            provision_generation: Some(1),
            boot_id: None,
            bound_at: UPDATED.into(),
        },
        runtime_services: services(&["old"]),
    }
}

#[test]
fn a_stored_scope_is_checked_as_a_whole() {
    let holder = ScopeHolder {
        managed: true,
        owner: "owner-a",
        runtime_valid: true,
        bound_at: Some(5),
        authorized_at: Some(5),
        created_at: Some(5),
        updated_at: Some(5),
        key_generation: 3,
        last_grant_floor: Some(2),
    };
    let valid = scope();
    assert!(service_scope_valid(Some(&valid), holder));
    assert!(service_scope_valid(
        None,
        ScopeHolder {
            managed: false,
            ..holder
        }
    ));
    let holders: [fn(&mut ScopeHolder<'_>); 11] = [
        |holder| holder.managed = false,
        |holder| holder.owner = "owner-b",
        |holder| holder.runtime_valid = false,
        |holder| holder.bound_at = Some(6),
        |holder| holder.bound_at = None,
        |holder| holder.authorized_at = None,
        |holder| holder.created_at = Some(6),
        |holder| holder.created_at = None,
        |holder| holder.updated_at = Some(4),
        |holder| holder.key_generation = 2,
        |holder| holder.last_grant_floor = Some(3),
    ];
    for change in holders {
        let mut changed = holder;
        change(&mut changed);
        assert!(!service_scope_valid(Some(&valid), changed), "{changed:?}");
    }
    let scopes: [fn(&mut SandboxServiceScopeRevision); 10] = [
        |scope| scope.revision = 0,
        |scope| scope.services.clear(),
        |scope| scope.services.reverse(),
        |scope| scope.services[0] = ServiceId::new("a/b"),
        |scope| scope.connection = Some(connection("db", "main")),
        |scope| scope.runtime.provision_generation = None,
        |scope| scope.runtime.provision_generation = Some(0),
        |scope| scope.runtime_services.push(ServiceId::new("old")),
        |scope| scope.runtime_services[0] = ServiceId::new(""),
        |scope| scope.credential_generation_floor = 0,
    ];
    for change in scopes {
        let mut changed = valid.clone();
        change(&mut changed);
        assert!(!service_scope_valid(Some(&changed), holder), "{changed:?}");
    }
}

fn request<'a>(
    list: &'a [ServiceId],
    retained: Option<&'a ServiceConnectionSelection>,
) -> ScopeRequest<'a> {
    ScopeRequest {
        caller: "owner-a",
        owner: "owner-a",
        managed: true,
        status: SandboxStatus::Active,
        services: list,
        requested_connection: None,
        retained_connection: retained,
        runtime_generation: Some(1),
        background_checkpoint: false,
        checkpoint_capture: false,
        credential_delivered: true,
        credential_current: true,
        credential_outdated: false,
        credential_pending: false,
        revocations_open: false,
        requested_at: Some(5),
        updated_at: Some(5),
        scope_revision: Some(4),
        key_generation: 7,
        sandbox_revision: 9,
    }
}

#[test]
fn only_a_settled_sandbox_changes_its_scope() {
    let list = services(&["web", "api"]);
    let foreign = connection("db", "main");
    let admitted = request(&list, None);
    assert!(scope_change_admitted(&admitted));
    assert!(scope_change_admitted(&request(&list, Some(&foreign))));
    let refusals: Vec<ScopeRequest<'_>> = vec![
        ScopeRequest {
            caller: "owner-b",
            ..admitted
        },
        ScopeRequest {
            managed: false,
            ..admitted
        },
        ScopeRequest {
            status: SandboxStatus::Paused,
            ..admitted
        },
        ScopeRequest {
            services: &[],
            ..admitted
        },
        ScopeRequest {
            requested_connection: Some(&foreign),
            ..admitted
        },
        ScopeRequest {
            runtime_generation: None,
            ..admitted
        },
        ScopeRequest {
            runtime_generation: Some(0),
            ..admitted
        },
        ScopeRequest {
            background_checkpoint: true,
            ..admitted
        },
        ScopeRequest {
            checkpoint_capture: true,
            ..admitted
        },
        ScopeRequest {
            credential_delivered: false,
            ..admitted
        },
        ScopeRequest {
            credential_current: false,
            ..admitted
        },
        ScopeRequest {
            credential_outdated: true,
            ..admitted
        },
        ScopeRequest {
            credential_pending: true,
            ..admitted
        },
        ScopeRequest {
            revocations_open: true,
            ..admitted
        },
        ScopeRequest {
            requested_at: Some(4),
            ..admitted
        },
        ScopeRequest {
            requested_at: None,
            ..admitted
        },
        ScopeRequest {
            updated_at: None,
            ..admitted
        },
    ];
    for refused in &refusals {
        assert!(!scope_change_admitted(refused), "{refused:?}");
        assert!(scope_plan(refused).is_none());
    }
}

#[test]
fn a_repeated_service_refuses_the_list() {
    assert_eq!(exact_service_list(&[]), Some(vec![]));
    assert_eq!(
        exact_service_list(&services(&["web", "api", "Z"])),
        Some(services(&["Z", "api", "web"]))
    );
    for repeated in [&["a", "a"][..], &["a", "b", "a"], &["b", "a", "b", "c"]] {
        assert_eq!(exact_service_list(&services(repeated)), None);
    }
}

#[test]
fn a_retained_connection_stays_while_it_fits() {
    let list = services(&["api", "web"]);
    let (web, api, db) = (
        connection("web", "main"),
        connection("api", "main"),
        connection("db", "main"),
    );
    assert_eq!(scope_connection(Some(&api), Some(&web), &list), Some(&api));
    assert_eq!(scope_connection(None, Some(&web), &list), Some(&web));
    assert_eq!(scope_connection(None, Some(&db), &list), None);
    assert_eq!(scope_connection(None, None, &list), None);
}

#[test]
fn a_plan_counts_every_number_once() {
    let list = services(&["web", "api"]);
    let web = connection("web", "main");
    let base = request(&list, Some(&web));
    let plan = scope_plan(&base).unwrap();
    assert_eq!(plan.services, services(&["api", "web"]));
    assert_eq!(plan.connection, Some(&web));
    assert_eq!(
        (
            plan.scope_revision,
            plan.credential_generation_floor,
            plan.sandbox_revision
        ),
        (5, 8, 10)
    );
    let first = scope_plan(&ScopeRequest {
        scope_revision: None,
        ..base
    })
    .unwrap();
    assert_eq!(first.scope_revision, 1);
    let last = scope_plan(&ScopeRequest {
        key_generation: u64::MAX - 2,
        ..base
    })
    .unwrap();
    assert_eq!(last.credential_generation_floor, u64::MAX - 1);
    for full in [
        ScopeRequest {
            scope_revision: Some(u64::MAX),
            ..base
        },
        ScopeRequest {
            key_generation: u64::MAX - 1,
            ..base
        },
        ScopeRequest {
            key_generation: u64::MAX,
            ..base
        },
        ScopeRequest {
            sandbox_revision: u64::MAX,
            ..base
        },
    ] {
        assert!(scope_plan(&full).is_none());
    }
    let twice = services(&["web", "web"]);
    assert!(scope_plan(&ScopeRequest {
        services: &twice,
        ..base
    })
    .is_none());
}

#[test]
fn an_owner_changes_the_scope_of_a_live_sandbox() {
    let mut sandbox = sandbox();
    let original = sandbox.clone();
    let owner = original.owner.clone();
    let list = services(&["web", "api"]);
    assert!(sandbox
        .revise_live_service_access(&SubjectId("owner-b".into()), &list, LATER.into())
        .is_err());
    assert_eq!(sandbox, original);
    let scope = sandbox
        .revise_live_service_access_with_connection(
            &owner,
            &list,
            Some(connection("web", "main")),
            LATER.into(),
        )
        .unwrap();
    assert_eq!(scope.revision, 1);
    assert_eq!(scope.services, services(&["api", "web"]));
    assert_eq!(scope.connection, Some(connection("web", "main")));
    assert_eq!(scope.credential_generation_floor, 2);
    assert_eq!(scope.runtime, original.runtime.clone().unwrap());
    let mut expected = original;
    expected.credential.key_generation = 2;
    expected.credential.service_scope = Some(scope);
    expected.revision += 1;
    expected.updated_at = LATER.into();
    assert_eq!(sandbox, expected);
    // The new credential is not delivered yet, so a second change waits.
    assert!(sandbox
        .revise_live_service_access(&owner, &list, LATER.into())
        .is_err());
}
