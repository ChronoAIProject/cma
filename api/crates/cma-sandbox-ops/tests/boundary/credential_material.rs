use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use cma_sandbox_ops::credential_material::IssuanceIdentity;
use cma_sandbox_ops::credential_material_rules::*;

#[test]
fn github_connection_matches_rule() {
    assert!(github_connection_matches("api-github", "one", "one"));
    assert!(!github_connection_matches("github", "one", "one"));
    assert!(!github_connection_matches("api-github", "one", "other"));
}

#[test]
fn repository_scope_matches_rule() {
    let binding = |repository, public| Some(RepositoryBinding { repository, public });
    assert!(repository_scope_matches(None, None));
    assert!(repository_scope_matches(
        binding("owner/repo", true),
        binding("owner/repo", true)
    ));
    assert!(!repository_scope_matches(
        binding("owner/repo", true),
        binding("owner/repo", false)
    ));
    assert!(!repository_scope_matches(
        binding("owner/repo", true),
        binding("foreign/repo", true)
    ));
    assert!(!repository_scope_matches(binding("owner/repo", true), None));
}

#[test]
fn credential_route_allowed_rule() {
    assert!(credential_route_allowed(true, Some(true)));
    assert!(!credential_route_allowed(false, Some(true)));
    assert!(!credential_route_allowed(true, Some(false)));
    assert!(credential_route_allowed(false, None));
}

#[test]
fn material_digest_matches_rule() {
    assert!(material_digest_matches("provided-same", "provided-same"));
    assert!(!material_digest_matches("provided-same", "provided-other"));
    assert!(!material_digest_matches("provided-same", "same"));
}

#[test]
fn material_owner_rule() {
    assert!(material_owner("s", "s", "owner", "owner", true));
    assert!(!material_owner("s", "s", "foreign", "owner", true));
    assert!(!material_owner("s", "s", "owner", "owner", false));
    assert!(!material_owner("s", "foreign", "owner", "owner", true));
}

#[test]
fn image_credential_matches_exact_custody() {
    let authority = CredentialAuthorityIdentity {
        generation: 5,
        provider_key_id: "provider-key",
        provider_state_version: 7,
        issued_at: "now",
        expires_at: "later",
        grant_fingerprint: "current-grants",
    };
    let source = CredentialSourceIdentity::Binding {
        id: "binding",
        endpoint: Some("https://tools.example"),
    };
    let admitted = ImageCredentialIdentity {
        sandbox: "sandbox",
        owner: "owner",
        source,
        authority,
    };
    assert!(image_credential_identity_matches(admitted, admitted));
    for observed in [
        ImageCredentialIdentity {
            sandbox: "foreign",
            ..admitted
        },
        ImageCredentialIdentity {
            owner: "foreign",
            ..admitted
        },
        ImageCredentialIdentity {
            source: CredentialSourceIdentity::Binding {
                id: "binding",
                endpoint: None,
            },
            ..admitted
        },
        ImageCredentialIdentity {
            source: CredentialSourceIdentity::Binding {
                id: "binding",
                endpoint: Some("https://different.example"),
            },
            ..admitted
        },
        ImageCredentialIdentity {
            source: CredentialSourceIdentity::Provided { digest: "binding" },
            ..admitted
        },
        ImageCredentialIdentity {
            authority: CredentialAuthorityIdentity {
                provider_state_version: 8,
                ..authority
            },
            ..admitted
        },
        ImageCredentialIdentity {
            authority: CredentialAuthorityIdentity {
                grant_fingerprint: "previous-grants",
                ..authority
            },
            ..admitted
        },
    ] {
        assert!(!image_credential_identity_matches(observed, admitted));
    }

    let connected = ImageCredentialIdentity {
        source: CredentialSourceIdentity::ManagedConnection {
            service: "api-github",
            connection: "connection",
            repository: "owner/repo",
            public_repository: true,
        },
        ..admitted
    };
    assert!(image_credential_identity_matches(connected, connected));
    let private = ImageCredentialIdentity {
        source: CredentialSourceIdentity::ManagedConnection {
            service: "api-github",
            connection: "connection",
            repository: "owner/repo",
            public_repository: false,
        },
        ..connected
    };
    assert!(!image_credential_identity_matches(private, connected));
}

#[test]
fn replayed_material_rule() {
    let prepared = IssuanceIdentity::Prepared {
        provider_identity: "issuer".into(),
        request_digest: "digest".into(),
    };
    assert!(replayed_material(
        &prepared,
        7,
        7,
        2,
        2,
        "at",
        "at",
        Some(51),
        50
    ));
    assert!(!replayed_material(
        &prepared,
        7,
        7,
        2,
        2,
        "at",
        "at",
        Some(50),
        50
    ));
    assert!(!replayed_material(
        &prepared,
        8,
        7,
        2,
        2,
        "at",
        "at",
        Some(51),
        50
    ));
    assert!(!replayed_material(
        &prepared,
        7,
        7,
        2,
        2,
        "other",
        "at",
        Some(51),
        50
    ));
    assert!(!replayed_material(
        &IssuanceIdentity::LegacyUnobserved,
        7,
        7,
        2,
        2,
        "at",
        "at",
        Some(51),
        50
    ));
    assert!(!replayed_material(
        &prepared,
        7,
        7,
        3,
        2,
        "at",
        "at",
        Some(51),
        50
    ));
    assert!(!replayed_material(
        &prepared, 7, 7, 2, 2, "at", "at", None, 50
    ));
}

#[test]
fn issuance_identity_keeps_durable_wire_forms() {
    let prepared = IssuanceIdentity::Prepared {
        provider_identity: "issuer".into(),
        request_digest: "digest".into(),
    };
    let prepared_wire = serde_json::json!({
        "kind": "prepared",
        "provider_identity": "issuer",
        "request_digest": "digest",
    });
    let legacy_wire = serde_json::json!({"kind": "legacy_unobserved"});
    assert_eq!(serde_json::to_value(&prepared).unwrap(), prepared_wire);
    assert_eq!(
        serde_json::from_value::<IssuanceIdentity>(prepared_wire).unwrap(),
        prepared
    );
    assert_eq!(
        serde_json::to_value(&IssuanceIdentity::LegacyUnobserved).unwrap(),
        legacy_wire
    );
    assert_eq!(
        serde_json::from_value::<IssuanceIdentity>(legacy_wire).unwrap(),
        IssuanceIdentity::LegacyUnobserved
    );
    assert!(
        serde_json::from_value::<IssuanceIdentity>(serde_json::json!({
            "kind": "prepared",
            "provider_identity": "issuer",
            "request_digest": "digest",
            "unrecognized": true,
        }))
        .is_err()
    );
}

#[test]
fn issuer_retryable_status_rule() {
    assert!(issuer_retryable_status(429));
    assert!(issuer_retryable_status(500));
    assert!(issuer_retryable_status(503));
    assert!(!issuer_retryable_status(499));
    assert!(!issuer_retryable_status(401));
}

#[test]
fn legacy_retirement_scope_rule() {
    assert!(legacy_retirement_scope(None, Some(7)));
    assert!(!legacy_retirement_scope(None, None));
    assert!(!legacy_retirement_scope(Some(6), Some(7)));
}

#[test]
fn retirement_observation_current_rule() {
    assert!(retirement_observation_current(true, Some(7), Some(7)));
    assert!(retirement_observation_current(true, None, None));
    assert!(!retirement_observation_current(true, None, Some(7)));
    assert!(!retirement_observation_current(true, Some(6), Some(7)));
    assert!(!retirement_observation_current(false, Some(8), Some(7)));
}

#[test]
fn retirement_verdict_rule() {
    use RetirementVerdict::*;
    assert_eq!(retirement_verdict(true, true, true), Admitted);
    assert_eq!(retirement_verdict(false, true, true), Replaced);
    assert_eq!(retirement_verdict(false, false, true), RenewObserved);
    assert_eq!(retirement_verdict(false, false, false), RenewAdmitted);
}

#[test]
fn issuance_resume_rule() {
    use IssuanceResume::*;
    assert_eq!(issuance_resume(false, true, false, 7, 7, 6, true), Foreign);
    assert_eq!(issuance_resume(true, true, false, 7, 7, 6, false), Observe);
    assert_eq!(issuance_resume(true, true, true, 7, 7, 7, true), Uncertain);
    assert_eq!(
        issuance_resume(true, false, true, 7, 7, 6, false),
        Uncertain
    );
    assert_eq!(issuance_resume(true, false, true, 7, 7, 6, true), Replay);
    assert_eq!(issuance_resume(true, false, true, 7, 8, 6, true), Uncertain);
    assert_eq!(issuance_resume(true, false, true, 7, 8, 7, true), New);
}

#[test]
fn issuance_scope_current_rule() {
    assert!(issuance_scope_current(8, 7, true));
    assert!(!issuance_scope_current(7, 7, true));
    assert!(!issuance_scope_current(8, 7, false));
}

#[test]
fn issuance_operation_allowed_rule() {
    use CredentialIssuanceOperation::{Create, Revive};
    use MajorOpKind::{ClaimPreparedSandbox, PauseSandbox, ProvisionSandbox, ReviveSandbox};
    use OpExecPhase::{Executing, FencingRollback};

    assert!(issuance_operation_allowed(
        "s",
        "s",
        Create,
        ClaimPreparedSandbox,
        Executing
    ));
    assert!(!issuance_operation_allowed(
        "foreign",
        "s",
        Create,
        ClaimPreparedSandbox,
        Executing,
    ));
    assert!(!issuance_operation_allowed(
        "s",
        "s",
        Create,
        PauseSandbox,
        Executing
    ));
    assert!(!issuance_operation_allowed(
        "s",
        "s",
        Create,
        ClaimPreparedSandbox,
        FencingRollback,
    ));

    for (request, kind, expected) in [
        (Create, ProvisionSandbox, true),
        (Revive, ReviveSandbox, true),
        (Revive, ClaimPreparedSandbox, false),
        (Revive, ProvisionSandbox, false),
        (Create, ReviveSandbox, false),
        (Revive, PauseSandbox, false),
    ] {
        assert_eq!(
            issuance_operation_allowed("s", "s", request, kind, Executing),
            expected,
            "{request:?} from {kind:?}"
        );
        assert!(!issuance_operation_allowed(
            "foreign", "s", request, kind, Executing
        ));
        assert!(!issuance_operation_allowed(
            "s",
            "s",
            request,
            kind,
            FencingRollback
        ));
    }
}

#[test]
fn issuance_generation_allowed_rule() {
    assert!(issuance_generation_allowed(None, 3, 4));
    assert!(!issuance_generation_allowed(Some(4), 3, 4));
    assert!(!issuance_generation_allowed(None, 4, 4));
    assert!(!issuance_generation_allowed(None, u64::MAX, 4));
    assert!(issuance_generation_allowed(None, u64::MAX - 1, u64::MAX));
    assert!(!issuance_generation_allowed(None, u64::MAX, 0));
}

#[test]
fn mint_write_disposition_rule() {
    use MintWriteDisposition::{Refused, Uncertain, Written};

    assert_eq!(mint_write_disposition(&Ok::<_, &str>(true)), Written);
    assert_eq!(mint_write_disposition(&Ok::<_, &str>(false)), Refused);
    assert_eq!(
        mint_write_disposition(&Err("store response lost")),
        Uncertain
    );
}

#[test]
fn mint_result_matches_rule() {
    assert!(mint_result_matches(
        "owner", "owner", true, true, true, true
    ));
    assert!(!mint_result_matches(
        "foreign", "owner", true, true, true, true
    ));
    assert!(!mint_result_matches(
        "owner", "owner", true, false, true, true
    ));
    assert!(!mint_result_matches(
        "owner", "owner", true, true, false, true
    ));
    assert!(!mint_result_matches(
        "owner", "owner", true, true, true, false
    ));
}

#[test]
fn rejected_mint_refusal_rule() {
    use RejectedMintRefusal::*;
    for status in [408, 429, 500, 503, 599] {
        assert_eq!(rejected_mint_refusal(status), Retry);
    }
    for status in [404, 409] {
        assert_eq!(rejected_mint_refusal(status), Inspect);
    }
    for status in [200, 401, 403, 410, 499, 600] {
        assert_eq!(rejected_mint_refusal(status), Stop);
    }
}
