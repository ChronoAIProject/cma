use cma_sandbox_ops::reconciliation_startup_targets::{
    independent,
    rules::{startup_target_alias_valid, startup_target_claim_aliases, StartupAliasKind},
};

#[test]
fn claims_require_every_exact_alias() {
    assert!(startup_target_alias_valid("member"));
    assert!(startup_target_alias_valid(&"é".repeat(4096)));
    assert!(!startup_target_alias_valid(&"é".repeat(4097)));
    assert!(!startup_target_alias_valid("a\u{80}b"));
    assert!(!startup_target_alias_valid(""));
    let exact = startup_target_claim_aliases("claim", "uid", Some("member")).unwrap();
    assert_eq!(
        exact.map(|alias| (alias.kind, alias.value)),
        [
            (StartupAliasKind::NativeClaim, "claim"),
            (StartupAliasKind::NativeClaimUid, "uid"),
            (StartupAliasKind::NativeMember, "member"),
        ],
    );
    assert!(startup_target_claim_aliases("claim", "uid", None).is_none());
    assert!(startup_target_claim_aliases("claim", "", Some("member")).is_none());
}

#[test]
fn startup_overlap_uses_all_actual_binding_aliases() {
    let (first, _) = super::runtime_authority_fixture();
    let mut second = first.clone();
    second.id = layer2_core::SandboxId("second".into());
    second.lifecycle.home = None;
    second.lifecycle.suspended_runtime = first.runtime.clone().map(Box::new);
    second.runtime.as_mut().unwrap().runtime_id = "another-handle".into();

    assert_eq!(
        independent([&first, &second].into_iter()),
        Err("overlapping_targets")
    );
    second.lifecycle.suspended_runtime = None;
    let handles = independent([&first, &second].into_iter()).unwrap();
    assert_eq!(
        handles
            .iter()
            .map(|handle| handle.as_str())
            .collect::<Vec<_>>(),
        ["runtime-old", "another-handle"]
    );
    second.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:member:uid".into();
    assert_eq!(independent([&second].into_iter()), Err("ambiguous_targets"));

    use layer2_core::sandbox::{SandboxHome, SandboxNativePool};
    use layer3_adapter::agent_sandbox::NativePoolCleanup;
    let attachment = super::home_retirement::attachment();
    let claim = attachment
        .receipt
        .native_authority
        .as_ref()
        .unwrap()
        .claim
        .clone();
    second.lifecycle.home = Some(Box::new(SandboxHome {
        request: attachment.request,
        receipt: Some(attachment.receipt),
        released: false,
        native_pool: Some(Box::new(SandboxNativePool {
            request: claim.request.clone(),
            claim: Some(claim.clone()),
            cleanup: None,
            cleaned: false,
        })),
    }));
    let handles = independent([&second].into_iter()).unwrap();
    assert_eq!(handles[0].as_str(), "agent-sandbox:member:uid");

    second
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .native_pool
        .as_mut()
        .unwrap()
        .claim = None;
    assert_eq!(independent([&second].into_iter()), Err("ambiguous_targets"));

    let pool = second
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .native_pool
        .as_mut()
        .unwrap();
    pool.claim = Some(claim.clone());
    pool.cleanup = Some(NativePoolCleanup {
        request: claim.request.clone(),
        claim: Some(claim),
        members: Vec::new(),
    });
    assert_eq!(independent([&second].into_iter()), Err("ambiguous_targets"));
}
