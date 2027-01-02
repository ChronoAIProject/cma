use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    sandbox_credential_validation::*,
    status::SandboxStatus,
};

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn retirement_credential_requires_live_managed_operation_and_original_consent() {
    let lease = ActiveOpLease::successor(
        None,
        "retire".into(),
        MajorOpKind::RetireSandbox,
        "member".into(),
        100,
    )
    .unwrap();
    assert!(retirement_credential_route(
        SandboxStatus::Retiring,
        Some(&lease),
        true
    ));
    assert!(!retirement_credential_route(
        SandboxStatus::Retiring,
        None,
        true
    ));
    assert!(!retirement_credential_route(
        SandboxStatus::Retired,
        Some(&lease),
        true
    ));
    assert!(!retirement_credential_route(
        SandboxStatus::Retiring,
        Some(&lease),
        false
    ));
    let scope = [4; 32];
    let changed = [5; 32];
    let authority = |generation, granted_at_ms, scope| RetirementCredential {
        generation,
        granted_at_ms,
        scope,
    };
    assert!(retirement_credential_admission(
        100,
        &scope,
        None,
        false,
        authority(None, 101, &scope)
    ));
    assert!(!retirement_credential_admission(
        100,
        &scope,
        None,
        true,
        authority(None, 100, &scope)
    ));
    assert!(!retirement_credential_admission(
        100,
        &scope,
        Some(3),
        true,
        authority(None, 101, &scope)
    ));
    assert!(!retirement_credential_admission(
        100,
        &scope,
        Some(3),
        true,
        authority(Some(2), 101, &scope)
    ));
    assert!(retirement_credential_admission(
        100,
        &scope,
        Some(3),
        true,
        authority(Some(3), 100, &scope)
    ));
    assert!(!retirement_credential_admission(
        100,
        &scope,
        Some(3),
        true,
        authority(Some(3), 101, &changed)
    ));
    assert!(retirement_credential_admission(
        100,
        &scope,
        None,
        true,
        authority(Some(3), 100, &changed)
    ));
}

#[test]
fn credential_sources_preserve_binding_and_provided_receipts() {
    let endpoint = "https://synthetic.invalid/tool";
    let bound = CredentialSource::Binding {
        identifier_valid: true,
        endpoint: Some(endpoint),
    };
    let rejected = CredentialSource::Binding {
        identifier_valid: false,
        endpoint: Some(endpoint),
    };
    assert!(sandbox_credential_source(bound));
    assert!(!sandbox_credential_source(rejected));
    assert!(!sandbox_credential_source(CredentialSource::Provided(
        &DIGEST.to_ascii_uppercase()
    )));
    let key = format!("provided-{DIGEST}");
    assert!(supplied_credential_key(key.as_bytes(), DIGEST.as_bytes()));
    assert!(!supplied_credential_key(key.as_bytes(), b"x"));
    assert!(!supplied_credential_key(
        key.to_ascii_uppercase().as_bytes(),
        b""
    ));
    let receipt = RecordedCredential {
        generation: 1,
        provider_key: &key,
        provider_version: 1,
        expiry: "",
        grant_fingerprint: DIGEST,
    };
    assert!(sandbox_credential_accepts(bound, receipt));
    assert!(!sandbox_credential_accepts(rejected, receipt));
    assert!(sandbox_credential_accepts(
        CredentialSource::Provided(DIGEST),
        receipt
    ));
    assert!(!sandbox_credential_accepts(
        CredentialSource::Provided(&"f".repeat(64)),
        receipt
    ));
    assert!(!sandbox_credential_accepts(
        CredentialSource::Managed,
        receipt
    ));
    assert!(!sandbox_credential_accepts(
        CredentialSource::Provided(""),
        receipt
    ));
    let managed = RecordedCredential {
        expiry: "legacy expiry text",
        ..receipt
    };
    assert!(sandbox_credential_accepts(
        CredentialSource::Managed,
        managed
    ));
}

#[test]
fn credential_state_preserves_delivery_generation_and_debt() {
    let managed = CredentialSource::Managed;
    let key = RecordedCredential {
        generation: 2,
        provider_key: "provider-key",
        provider_version: 1,
        expiry: "retained expiry",
        grant_fingerprint: DIGEST,
    };
    assert!(sandbox_credential_authority(managed, key, 2));
    assert!(!sandbox_credential_authority(managed, key, 1));
    assert!(sandbox_credential_access(managed, &[()], Some(&())));
    assert!(!sandbox_credential_access::<(), _>(
        CredentialSource::Provided(DIGEST),
        &[],
        Some(&())
    ));
    assert!(sandbox_credential_delivery(true, Some(&key), Some(2), 2));
    assert!(!sandbox_credential_delivery::<()>(true, None, Some(2), 2));
    assert!(!sandbox_credential_delivery(true, Some(&key), Some(1), 2));
    assert!(sandbox_credential_debt(
        "previous",
        Some("current"),
        Some("pending")
    ));
    assert!(!sandbox_credential_debt(
        "pending",
        Some("current"),
        Some("pending")
    ));
    assert!(!sandbox_credential_debt("\u{2003}", None, None));
    assert!(sandbox_credential_work(1, Some(DIGEST)));
    assert!(!sandbox_credential_work(0, None));
    assert!(!sandbox_credential_work(1, Some("invalid")));
}

#[test]
fn sandbox_retirement_keeps_the_optional_original_recovery() {
    use SandboxStatus::{Active, Retiring};
    let held = ActiveOpLease::successor(
        None,
        "retire".into(),
        MajorOpKind::RetireSandbox,
        "member".into(),
        100,
    )
    .unwrap();
    let scope = [4; 32];
    let foreign = [5; 32];
    let recorded = |admitted| {
        Some(RecordedRetirementRecovery {
            newer_than_ms: 100,
            expected_scope: &scope,
            previous_generation: None,
            authorization_updated: false,
            admitted,
        })
    };
    let admitted = |scope| {
        Some(RetirementCredential {
            granted_at_ms: 101,
            scope,
            generation: Some(1),
        })
    };
    assert!(sandbox_retirement_recovery(Active, None, false, None));
    assert!(!sandbox_retirement_recovery(
        Active,
        Some(&held),
        true,
        recorded(None)
    ));
    assert!(!sandbox_retirement_recovery(
        Retiring,
        None,
        true,
        recorded(admitted(&scope))
    ));
    assert!(sandbox_retirement_recovery(
        Retiring,
        Some(&held),
        true,
        recorded(None)
    ));
    assert!(!sandbox_retirement_recovery(
        Retiring,
        Some(&held),
        false,
        recorded(admitted(&scope))
    ));
    assert!(!sandbox_retirement_recovery(
        Retiring,
        Some(&held),
        true,
        recorded(admitted(&foreign))
    ));
    assert!(sandbox_retirement_recovery(
        Retiring,
        Some(&held),
        true,
        recorded(admitted(&scope))
    ));
}
