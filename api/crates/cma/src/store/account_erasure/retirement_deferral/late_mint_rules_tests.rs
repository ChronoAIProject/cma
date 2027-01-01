use super::late_mint_rules::{
    late_mint_connection, late_mint_reference, late_mint_sandbox_matches, late_mint_target_matches,
    payable_mint_next, LateMintSandbox, MintConnection, MintReference, MintTarget,
    PayableMintAuthority, PayableMintNext,
};
use layer2_core::sandbox::SandboxStatus;

#[test]
fn late_mint_requires_the_exact_managed_and_fenced_sandbox() {
    let exact = LateMintSandbox {
        status: SandboxStatus::Retiring.as_str(),
        sandbox: "sandbox-a",
        owner: "owner-a",
        managed: true,
        issuance_fence: Some(1),
    };
    for (sandbox, owner) in [("sandbox-b", "owner-a"), ("sandbox-a", "owner-b")] {
        assert!(!late_mint_sandbox_matches(
            LateMintSandbox { ..exact },
            sandbox,
            owner
        ));
    }
    for changed in [
        LateMintSandbox {
            status: SandboxStatus::Active.as_str(),
            ..exact
        },
        LateMintSandbox {
            managed: false,
            ..exact
        },
        LateMintSandbox {
            issuance_fence: None,
            ..exact
        },
        LateMintSandbox {
            issuance_fence: Some(0),
            ..exact
        },
    ] {
        assert!(!late_mint_sandbox_matches(changed, "sandbox-a", "owner-a"));
    }
    let retired = LateMintSandbox {
        status: SandboxStatus::Retired.as_str(),
        ..exact
    };
    assert!(late_mint_sandbox_matches(exact, "sandbox-a", "owner-a"));
    assert!(late_mint_sandbox_matches(retired, "sandbox-a", "owner-a"));
}

#[test]
fn a_late_mint_uses_the_sealed_connection_when_present() {
    use MintConnection::{Continue, Refuse};
    assert!(matches!(late_mint_connection(None, None), Continue(None)));
    assert!(matches!(
        late_mint_connection(Some("a"), None),
        Continue(Some("a"))
    ));
    assert!(matches!(
        late_mint_connection(None, Some("a")),
        Continue(Some("a"))
    ));
    assert!(matches!(
        late_mint_connection(Some("a"), Some("a")),
        Continue(Some("a"))
    ));
    assert!(matches!(late_mint_connection(Some("a"), Some("b")), Refuse));
}

#[test]
fn late_mint_requires_an_unknown_prepared_issuance() {
    use super::late_mint_rules::{late_mint_issuance, LateMintIssuanceState};

    let prepared = Some(("provider", "request"));
    assert_eq!(
        late_mint_issuance(LateMintIssuanceState::Unknown, prepared),
        prepared
    );
    assert_eq!(
        late_mint_issuance(LateMintIssuanceState::Accepted, prepared),
        None
    );
    assert_eq!(
        late_mint_issuance(LateMintIssuanceState::Unknown, None),
        None
    );
    assert_eq!(
        late_mint_issuance(LateMintIssuanceState::Accepted, None),
        None
    );
}

#[test]
fn late_mint_checks_the_kind_before_the_exact_fence() {
    assert!(matches!(
        late_mint_reference(false, u64::MAX),
        MintReference::WrongKind
    ));
    assert!(matches!(
        late_mint_reference(true, i64::MAX as u64 + 1),
        MintReference::FenceOutOfRange
    ));
    assert!(matches!(
        late_mint_reference(true, i64::MAX as u64),
        MintReference::ReadDebt(i64::MAX)
    ));
}

#[test]
fn late_mint_authority_binds_all_three_target_fields() {
    let expected = MintTarget {
        operation: "operation",
        provider: "provider",
        request: "request",
    };
    assert!(!late_mint_target_matches(None, &expected));
    for (operation, provider, request, matched) in [
        ("operation", "provider", "request", true),
        ("foreign", "provider", "request", false),
        ("operation", "foreign", "request", false),
        ("operation", "provider", "foreign", false),
    ] {
        let stored = MintTarget {
            operation,
            provider,
            request,
        };
        assert_eq!(late_mint_target_matches(Some(stored), &expected), matched);
    }
}

#[test]
fn only_a_payable_mint_reads_or_uses_authority() {
    assert!(matches!(
        payable_mint_next::<&str>(false, None),
        PayableMintNext::NextReference
    ));
    assert!(matches!(
        payable_mint_next(false, Some(PayableMintAuthority::Bound(Some("connection")))),
        PayableMintNext::NextReference
    ));
    assert!(matches!(
        payable_mint_next::<&str>(true, None),
        PayableMintNext::ReadAuthority
    ));
    assert!(matches!(
        payable_mint_next::<&str>(true, Some(PayableMintAuthority::Legacy)),
        PayableMintNext::Use(None)
    ));
    assert!(matches!(
        payable_mint_next(true, Some(PayableMintAuthority::Bound(Some("connection")))),
        PayableMintNext::Use(Some("connection"))
    ));
    assert!(matches!(
        payable_mint_next::<&str>(true, Some(PayableMintAuthority::Bound(None))),
        PayableMintNext::Use(None)
    ));
    assert!(matches!(
        payable_mint_next::<&str>(true, Some(PayableMintAuthority::MissingTarget)),
        PayableMintNext::MissingTarget
    ));
}
