use cma_sandbox_domain::lease::startup_claim_scope::{claim_scope_admits, ClaimScope};

#[test]
fn a_member_looks_only_inside_its_own_scope() {
    let scope = ClaimScope {
        placed: true,
        protocol: 3,
        member: "member",
        local: Some("member"),
    };
    let admits = |scope: ClaimScope<'_>| claim_scope_admits(&scope, 3, "unclaimed");
    assert!(admits(scope));
    assert!(admits(ClaimScope {
        local: None,
        ..scope
    }));
    for refused in [
        ClaimScope {
            placed: false,
            ..scope
        },
        ClaimScope {
            protocol: 2,
            ..scope
        },
        ClaimScope {
            protocol: 4,
            ..scope
        },
        ClaimScope {
            local: Some("other"),
            ..scope
        },
        ClaimScope {
            member: "",
            local: None,
            ..scope
        },
        ClaimScope {
            member: "",
            local: Some(""),
            ..scope
        },
        ClaimScope {
            member: "unclaimed",
            local: None,
            ..scope
        },
        ClaimScope {
            member: "unclaimed",
            local: Some("unclaimed"),
            ..scope
        },
    ] {
        assert!(!admits(refused), "{refused:?}");
    }
}
