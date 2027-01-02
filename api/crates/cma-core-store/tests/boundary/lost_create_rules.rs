use cma_core_store::sandbox_transactions::{
    lost_create_rules::{
        guard_read, lost_create_guard, lost_create_intent, lost_create_issuer, lost_create_parent,
        lost_create_pending, lost_create_unissued, GuardRead, GuardReadError, LostCreate,
        LostCreateParent, LostIntent, LostRequest,
    },
    operation_claim_rules::LostIssuance,
};

const CREATE: LostCreate<'static> = LostCreate {
    sandbox: "sandbox",
    owner: "owner",
    request_key: "request",
    member: "successor",
    origin_fence: 4,
    fence: 6,
    lost: LostIssuance::Predecessor,
};

const INTENT: LostIntent<'static> = LostIntent {
    sandbox: "sandbox",
    owner: "owner",
    request_key: "request",
    generation: 1,
    fence: 4,
    holder: "holder",
    unknown: true,
    request: Some(("provider", "digest")),
};

const REQUEST: LostRequest<'static> = LostRequest {
    holder: "holder",
    provider: "provider",
    digest: "digest",
};

fn settled() -> LostCreate<'static> {
    LostCreate {
        lost: LostIssuance::Settled,
        ..CREATE
    }
}

#[test]
fn only_the_unissued_sandbox_of_the_create_is_admitted() {
    let parent = LostCreateParent {
        sandbox: "sandbox",
        managed: true,
        next_generation: Some(1),
        current: false,
        pending: false,
    };
    assert_eq!(lost_create_parent("sandbox", Some((parent, 7))), Some(7));
    assert_eq!(lost_create_parent::<u8>("sandbox", None), None);
    for changed in [
        LostCreateParent {
            sandbox: "other",
            ..parent
        },
        LostCreateParent {
            managed: false,
            ..parent
        },
        LostCreateParent {
            next_generation: None,
            ..parent
        },
        LostCreateParent {
            next_generation: Some(2),
            ..parent
        },
        LostCreateParent {
            current: true,
            ..parent
        },
        LostCreateParent {
            pending: true,
            ..parent
        },
    ] {
        assert_eq!(
            lost_create_parent("sandbox", Some((changed, 7))),
            None,
            "{changed:?}"
        );
    }
}

#[test]
fn an_intent_must_be_the_unanswered_request_of_the_create() {
    let request = Some(REQUEST);
    for create in [CREATE, settled()] {
        assert_eq!(lost_create_intent(create, Some(INTENT)), request);
        assert_eq!(lost_create_intent(create, None), None);
        for changed in [
            LostIntent {
                sandbox: "other",
                ..INTENT
            },
            LostIntent {
                owner: "other",
                ..INTENT
            },
            LostIntent {
                request_key: "other",
                ..INTENT
            },
            LostIntent {
                generation: 2,
                ..INTENT
            },
            LostIntent { fence: 5, ..INTENT },
            LostIntent {
                holder: "",
                ..INTENT
            },
            LostIntent {
                unknown: false,
                ..INTENT
            },
            LostIntent {
                request: None,
                ..INTENT
            },
        ] {
            assert_eq!(
                lost_create_intent(create, Some(changed)),
                None,
                "{changed:?}"
            );
        }
    }
    let own = LostIntent {
        holder: "successor",
        ..INTENT
    };
    assert_eq!(lost_create_intent(CREATE, Some(own)), None);
    let sent = LostRequest {
        holder: "successor",
        ..REQUEST
    };
    assert_eq!(lost_create_intent(settled(), Some(own)), Some(sent));
    let first = LostCreate { fence: 4, ..CREATE };
    assert_eq!(lost_create_intent(first, Some(INTENT)), None);
    let first = LostCreate {
        fence: 4,
        ..settled()
    };
    assert_eq!(lost_create_intent(first, Some(INTENT)), request);
}

#[test]
fn a_guard_read_reports_only_a_driver_error() {
    assert_eq!(guard_read::<_, u8>(Ok(3)), GuardRead::Row(3));
    assert_eq!(
        guard_read::<u8, _>(Err(GuardReadError::Driver(4))),
        GuardRead::Driver(4)
    );
    assert_eq!(
        guard_read::<u8, u8>(Err(GuardReadError::Invalid)),
        GuardRead::Malformed
    );
    for refused in [
        GuardReadError::StaleFence,
        GuardReadError::Superseded,
        GuardReadError::Missing,
        GuardReadError::DuplicateConflict,
    ] {
        assert_eq!(
            guard_read::<u8, u8>(Err(refused)),
            GuardRead::Superseded,
            "{refused:?}"
        );
    }
    assert!(lost_create_unissued(false) && !lost_create_unissued(true));
}

#[test]
fn the_sandbox_names_its_exact_guard() {
    assert!(lost_create_guard("guard", Some("guard")));
    assert!(!lost_create_guard("guard", Some("other")));
    assert!(!lost_create_guard("guard", None));
}

#[test]
fn a_guard_must_be_pending_with_the_same_request() {
    let request = ("provider", "digest");
    let pending = Some("guard_pending");
    assert!(lost_create_pending(pending, false, Some(request), REQUEST));
    assert!(!lost_create_pending(pending, true, Some(request), REQUEST));
    assert!(!lost_create_pending(
        Some("pending"),
        false,
        Some(request),
        request
    ));
    assert!(!lost_create_pending(None, false, Some(request), REQUEST));
    for prepared in [None, Some(("other", "digest")), Some(("provider", "other"))] {
        assert!(
            !lost_create_pending(pending, false, prepared, REQUEST),
            "{prepared:?}"
        );
    }
}

#[test]
fn the_guard_must_name_the_holder_under_a_fence_of_the_create() {
    let named = |holder| LostRequest { holder, ..REQUEST };
    for (fence, successor, same) in [
        (-1, false, false),
        (3, false, false),
        (4, true, true),
        (5, true, true),
        (6, false, true),
        (7, false, false),
    ] {
        let issuer = |create| lost_create_issuer(create, REQUEST, Some("holder"), Some(fence));
        assert_eq!(issuer(CREATE), successor, "{fence}");
        assert_eq!(issuer(settled()), same, "{fence}");
    }
    assert!(!lost_create_issuer(
        settled(),
        "holder",
        Some("other"),
        Some(5)
    ));
    assert!(!lost_create_issuer(settled(), REQUEST, None, Some(5)));
    assert!(!lost_create_issuer(
        settled(),
        "holder",
        Some("holder"),
        None
    ));
    assert!(!lost_create_issuer(settled(), named(""), Some(""), Some(5)));
    assert!(!lost_create_issuer(
        CREATE,
        "successor",
        Some("successor"),
        Some(5)
    ));
    assert!(lost_create_issuer(
        settled(),
        "successor",
        Some("successor"),
        Some(5)
    ));
}
