//! Which additional services a Sandbox holds, and what a request by its owner adds.
use cma_sandbox_domain::credential::SandboxServiceGrant;
use cma_sandbox_domain::sandbox::service_access::grants::{
    added_services, grant_plan, grant_request_admitted, holds_name, new_services,
    service_grants_valid, GrantHolder, GrantPlan, GrantRequest,
};
use cma_sandbox_domain::sandbox_event::SandboxEventKind;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::{ServiceId, SubjectId};

mod sandbox_support;
use sandbox_support::sandbox;

const LATER: &str = "2026-01-02T03:04:06Z";

fn services(names: &[&str]) -> Vec<ServiceId> {
    names.iter().map(|name| ServiceId::new(*name)).collect()
}

#[test]
fn a_name_is_held_by_its_exact_bytes() {
    assert!(!holds_name(&[], "a"));
    assert!(holds_name(&["b", "a"], "a"));
    for other in ["A", "aa", "", "á", "a "] {
        assert!(!holds_name(&["b", "a"], other));
    }
}

#[test]
fn an_added_service_is_valid_and_new() {
    assert!(new_services(&["a"], &[]));
    assert!(new_services(&["a"], &services(&["b", "catalog entry"])));
    for refused in [&["a"][..], &["b", "a"], &["b", ""], &[" b"], &["b\n"]] {
        assert!(!new_services(&["a"], &services(refused)), "{refused:?}");
    }
}

fn grant(names: &[&str], floor: u64) -> SandboxServiceGrant {
    SandboxServiceGrant {
        services: services(names),
        authorized_by: SubjectId("owner-a".into()),
        authorized_at: LATER.into(),
        credential_generation_floor: floor,
    }
}

#[test]
fn stored_grants_are_checked_in_order() {
    let initial = services(&["base"]);
    let holder = GrantHolder {
        owner: "owner-a",
        initial: &initial,
        created_at: Some(3),
        updated_at: Some(5),
        key_generation: 3,
    };
    let two = [grant(&["a", "b"], 2), grant(&["c"], 3)];
    assert!(service_grants_valid(&two, &[Some(3), Some(5)], holder));
    assert!(service_grants_valid(&two, &[Some(4), Some(4)], holder));
    for times in [
        &[][..],
        &[Some(3)],
        &[Some(3), None],
        &[Some(2), Some(5)],
        &[Some(4), Some(3)],
        &[Some(3), Some(6)],
        &[Some(3), Some(4), Some(5)],
    ] {
        assert!(!service_grants_valid(&two, times, holder), "{times:?}");
    }
    let unknown = GrantHolder {
        created_at: None,
        ..holder
    };
    assert!(service_grants_valid(&[], &[], unknown));
    assert!(!service_grants_valid(&two, &[Some(3), Some(5)], unknown));
    let mut foreign = grant(&["c"], 3);
    foreign.authorized_by = SubjectId("owner-b".into());
    for second in [
        foreign,
        grant(&["c"], 2),
        grant(&["c"], 4),
        grant(&[], 3),
        grant(&["d", "c"], 3),
        grant(&["a"], 3),
        grant(&["base"], 3),
        grant(&["c", "c"], 3),
        grant(&[" c"], 3),
    ] {
        let changed = [two[0].clone(), second];
        assert!(
            !service_grants_valid(&changed, &[Some(3), Some(5)], holder),
            "{changed:?}"
        );
    }
    let many: Vec<String> = (10..42).map(|number| format!("s{number}")).collect();
    let names: Vec<&str> = many.iter().map(String::as_str).collect();
    let exact = [grant(&names[..16], 2), grant(&names[16..], 3)];
    assert!(service_grants_valid(&exact, &[Some(3), Some(3)], holder));
    let over = [grant(&names, 2), grant(&["t"], 3)];
    assert!(!service_grants_valid(&over, &[Some(3), Some(3)], holder));
}

#[test]
fn only_new_services_are_added() {
    let held = services(&["base", "web"]);
    assert_eq!(
        added_services(&held, &services(&["z", "web", "a", "z", "base", "B"])),
        services(&["B", "a", "z"])
    );
    assert_eq!(added_services(&held, &held), vec![]);
    assert_eq!(
        added_services(&[], &services(&["b", "a"])),
        services(&["a", "b"])
    );
}

fn request<'a>(list: &'a [ServiceId], held: &'a [ServiceId]) -> GrantRequest<'a> {
    GrantRequest {
        caller: "owner-a",
        owner: "owner-a",
        managed: true,
        services: list,
        held,
        settled: true,
        scoped: false,
        requested_at: Some(5),
        updated_at: Some(5),
        key_generation: 7,
        sandbox_revision: 9,
    }
}

#[test]
fn only_the_owner_asks_for_services() {
    let list = services(&["a"]);
    let base = request(&list, &[]);
    assert!(grant_request_admitted(&base));
    let full = vec![ServiceId::new("a"); 32];
    assert!(grant_request_admitted(&GrantRequest {
        services: &full,
        ..base
    }));
    let over = vec![ServiceId::new("a"); 33];
    let blank = services(&["a", ""]);
    for refused in [
        GrantRequest {
            caller: "owner-b",
            ..base
        },
        GrantRequest {
            managed: false,
            ..base
        },
        GrantRequest {
            services: &[],
            ..base
        },
        GrantRequest {
            services: &over,
            ..base
        },
        GrantRequest {
            services: &blank,
            ..base
        },
        GrantRequest {
            requested_at: Some(4),
            ..base
        },
        GrantRequest {
            requested_at: None,
            ..base
        },
        GrantRequest {
            updated_at: None,
            ..base
        },
    ] {
        assert!(!grant_request_admitted(&refused), "{refused:?}");
        assert!(grant_plan(&refused).is_none());
    }
}

#[test]
fn a_grant_waits_for_a_settled_sandbox() {
    let list = services(&["b", "a"]);
    let base = request(&list, &[]);
    let Some(GrantPlan::Add {
        services: added,
        credential_generation_floor,
        sandbox_revision,
    }) = grant_plan(&base)
    else {
        panic!("the services are new");
    };
    assert_eq!(added, services(&["a", "b"]));
    assert_eq!((credential_generation_floor, sandbox_revision), (8, 10));
    for refused in [
        GrantRequest {
            settled: false,
            ..base
        },
        GrantRequest {
            scoped: true,
            ..base
        },
        GrantRequest {
            key_generation: u64::MAX,
            ..base
        },
        GrantRequest {
            sandbox_revision: u64::MAX,
            ..base
        },
    ] {
        assert!(grant_plan(&refused).is_none(), "{refused:?}");
        let held = GrantRequest {
            held: &list,
            ..refused
        };
        assert!(matches!(grant_plan(&held), Some(GrantPlan::Unchanged)));
    }
}

#[test]
fn a_paused_sandbox_takes_a_grant_and_replays_its_event() {
    let mut sandbox = sandbox();
    sandbox.lifecycle.home_recovery = sandbox.lifecycle.select_home_recovery().unwrap();
    sandbox.status = SandboxStatus::Paused;
    sandbox.runtime = None;
    sandbox.validate().unwrap();
    let original = sandbox.clone();
    let owner = original.owner.clone();
    let grant = sandbox
        .grant_service_access(&owner, &services(&["web", "api"]), LATER.into())
        .unwrap()
        .unwrap();
    assert_eq!(grant.services, services(&["api", "web"]));
    assert_eq!(grant.credential_generation_floor, 2);
    let mut expected = original.clone();
    expected.credential.key_generation = 2;
    expected.credential.service_grants = vec![grant.clone()];
    expected.revision += 1;
    expected.updated_at = LATER.into();
    assert_eq!(sandbox, expected);
    let event = SandboxEventKind::ServiceAccessGranted { grant };
    assert_eq!(
        original.validate_service_access_transaction(&sandbox, &event, LATER),
        Ok(())
    );
    let mut other = sandbox.clone();
    other.name = "renamed".into();
    assert!(original
        .validate_service_access_transaction(&other, &event, LATER)
        .is_err());
    assert!(original
        .validate_service_access_transaction(&sandbox, &SandboxEventKind::Created, LATER)
        .is_err());
    let held = sandbox.clone();
    assert_eq!(
        sandbox.grant_service_access(&owner, &services(&["api"]), LATER.into()),
        Ok(None)
    );
    assert_eq!(sandbox, held);
}
