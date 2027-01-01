use cma_sandbox_domain::outbox_debt::{CredentialTarget, DebtResource};
use cma_sandbox_ops::outbox_settlement_rules::*;
use cma_types::{AgentId, SandboxId, WorkspaceId};

#[test]
fn debt_envelope_rule() {
    assert!(debt_envelope("key", "key", "key", 7, 7, 0));
    assert!(!debt_envelope("key", "other", "key", 7, 7, 0));
    assert!(!debt_envelope("key", "key", "key", 7, 8, 0));
    assert!(!debt_envelope("key", "key", "key", 7, 7, -1));
}
#[test]
fn debt_origin_lineage_rule() {
    let own = DebtResource::Sandbox(SandboxId("sandbox".into()));
    assert!(debt_origin_lineage(&own, "sandbox", 7, 8));
    assert!(!debt_origin_lineage(&own, "other", 7, 8));
    assert!(!debt_origin_lineage(&own, "sandbox", 0, 8));
    assert!(!debt_origin_lineage(&own, "sandbox", 9, 8));
    for child in [
        DebtResource::Workspace(WorkspaceId("workspace".into())),
        DebtResource::Agent(AgentId("agent".into())),
    ] {
        assert!(debt_origin_lineage(&child, "sandbox", 8, 8));
        assert!(!debt_origin_lineage(&child, "sandbox", 0, 8));
    }
}
#[test]
fn sealed_credential_roster_rule() {
    let key = CredentialTarget::Key {
        provider_identity: "owner-scope".into(),
        provider_key_id: "operation".into(),
    };
    let mint = CredentialTarget::Mint {
        mint_op_id: "operation".into(),
        provider_identity: "owner-scope".into(),
        request_digest: "digest".into(),
    };
    let check = |owner, sandbox, captured, expected| {
        sealed_credential_roster(owner, "owner", sandbox, "sandbox", captured, expected)
    };
    assert!(check(
        "owner",
        "sandbox",
        vec![key.clone(), mint.clone()],
        vec![mint.clone(), key.clone(), key.clone()]
    ));
    assert!(!check(
        "owner",
        "sandbox",
        vec![key.clone(), key.clone()],
        vec![key.clone()]
    ));
    assert!(!check("owner", "sandbox", vec![], vec![]));
    assert!(!check(
        "owner",
        "sandbox",
        vec![key.clone()],
        vec![mint.clone()]
    ));
    assert!(!check(
        "foreign",
        "sandbox",
        vec![key.clone()],
        vec![key.clone()]
    ));
    assert!(!check(
        "owner",
        "foreign",
        vec![key.clone()],
        vec![key.clone()]
    ));
    assert!(!check(
        "owner",
        "sandbox",
        vec![key.clone(), mint.clone()],
        vec![key.clone()]
    ));
    assert!(!check(
        "owner",
        "sandbox",
        vec![key.clone()],
        vec![key, mint]
    ));
}

#[test]
fn sealed_credential_entry_rule() {
    assert!(sealed_credential_entry(Some("ref"), Some(5), true));
    assert!(sealed_credential_entry(None, None, false));
    assert!(!sealed_credential_entry(None, Some(5), false));
    assert!(!sealed_credential_entry(Some("ref"), Some(0), true));
    assert!(!sealed_credential_entry(Some("ref"), None, false));
    assert!(!sealed_credential_entry(Some(""), None, true));
    assert!(!sealed_credential_entry(Some("a\u{2003}b"), None, true));
    let last = "é".repeat(64);
    assert!(sealed_credential_entry(Some(&last), None, true));
    let first_refused = format!("{last}x");
    assert!(!sealed_credential_entry(Some(&first_refused), None, true));
}
#[test]
fn prepared_home_released_rule() {
    assert!(prepared_home_released(true, Some(true)));
    assert!(prepared_home_released(true, None));
    assert!(!prepared_home_released(true, Some(false)));
    assert!(!prepared_home_released(false, Some(true)));
}
#[test]
fn slot_release_lineage_rule() {
    assert!(slot_release_lineage(false, 7, 8, 9));
    assert!(slot_release_lineage(true, 8, 8, 9));
    assert!(!slot_release_lineage(false, 8, 8, 9));
    assert!(!slot_release_lineage(true, 8, 8, 7));
}
#[test]
fn migrated_mint_payable_rule() {
    assert!(migrated_mint_payable(true, 0, false));
    assert!(!migrated_mint_payable(true, 1, false));
    assert!(!migrated_mint_payable(true, 0, true));
}
#[test]
fn retirement_reservation_fence_rule() {
    assert!(retirement_reservation_fence(2, 4, 2));
    assert!(retirement_reservation_fence(2, 4, 3));
    assert!(!retirement_reservation_fence(2, 4, 4));
    assert!(!retirement_reservation_fence(2, 4, 1));
}
#[test]
fn failed_home_dispatch_rule() {
    assert!(failed_home_dispatch(true, true, true, true, true));
    assert!(!failed_home_dispatch(true, true, true, true, false));
    assert!(!failed_home_dispatch(true, true, true, false, true));
}

#[test]
fn sealed_issuance_provider_rule() {
    let target = || SealedIssuanceTarget::Mint {
        operation: "original",
        provider: "the-provider",
        digest: "digest",
    };
    assert_eq!(
        sealed_issuance_provider(target(), "original", "digest", 1),
        Some("the-provider")
    );
    assert_eq!(
        sealed_issuance_provider(target(), "foreign", "digest", 1),
        None
    );
    assert_eq!(
        sealed_issuance_provider(target(), "original", "foreign", 1),
        None
    );
    assert_eq!(
        sealed_issuance_provider(target(), "original", "digest", 0),
        None
    );
    let max = i64::MAX as u64;
    let key = || SealedIssuanceTarget::Key("key-provider");
    assert_eq!(
        sealed_issuance_provider(key(), "mint", "digest", max),
        Some("key-provider")
    );
    assert_eq!(
        sealed_issuance_provider(key(), "mint", "digest", max + 1),
        None
    );
}
