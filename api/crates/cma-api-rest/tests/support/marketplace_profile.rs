use cma_api_rest::marketplace_profile_rules::*;

#[test]
fn marketplace_admission_and_fork_preserve_refusals() {
    assert_eq!(
        market_admission(Ok::<_, u8>(true)),
        MarketAdmission::Allowed
    );
    assert_eq!(
        market_admission(Ok::<_, u8>(false)),
        MarketAdmission::Disabled
    );
    assert_eq!(
        market_admission(Err::<bool, _>(7)),
        MarketAdmission::StoreUnavailable
    );
    assert_eq!(market_limit(None), Some(50));
    assert_eq!(market_limit(Some(1)), Some(1));
    assert_eq!(market_limit(Some(50)), Some(50));
    assert_eq!(market_limit(Some(0)), None);
    assert_eq!(market_limit(Some(51)), None);
    assert_eq!(market_fork(None), ForkRevision::Latest);
    assert_eq!(market_fork(Some(0)), ForkRevision::Refuse);
    assert_eq!(market_fork(Some(1)), ForkRevision::Exact(1));
    assert_eq!(market_fork(Some(u32::MAX)), ForkRevision::Exact(u32::MAX));
}

#[test]
fn marketplace_kind_and_locator_preserve_exact_identifiers() {
    let a = b"agp_default_v2";
    let w = b"wkp_default_v2";
    let s = b"sbp_default_v2";
    assert_eq!(
        market_kind("agent-profiles"),
        Some(MarketProfileKind::Agent)
    );
    assert_eq!(
        market_kind("workspace-profiles"),
        Some(MarketProfileKind::Workspace)
    );
    assert_eq!(
        market_kind("sandbox-profiles"),
        Some(MarketProfileKind::Sandbox)
    );
    assert_eq!(market_kind("Agent-Profiles"), None);
    assert_eq!(
        market_locator("agent-profiles", a, a, w, s),
        Some(MarketProfileKind::Agent)
    );
    assert_eq!(
        market_locator("workspace-profiles", w, a, w, s),
        Some(MarketProfileKind::Workspace)
    );
    assert_eq!(
        market_locator("sandbox-profiles", s, a, w, s),
        Some(MarketProfileKind::Sandbox)
    );
    assert_eq!(market_locator("agent-profiles", w, a, w, s), None);
    assert_eq!(
        market_locator(
            "workspace-profiles",
            b"wkp_0123456789abcdef0123456789abcdef",
            a,
            w,
            s
        ),
        Some(MarketProfileKind::Workspace)
    );
    assert_eq!(
        market_locator(
            "sandbox-profiles",
            b"sbp_A123456789abcdef0123456789abcdef",
            a,
            w,
            s
        ),
        None
    );
}

#[test]
fn marketplace_trust_and_reference_order_preserve_exact_scope() {
    assert!(market_trust("owner", "other", 1, 0, &[]));
    assert!(market_trust("owner", "other", 0, 1, &[]));
    assert!(!market_trust("owner", "owner", 1, 1, &[]));
    assert!(!market_trust(
        "owner",
        "other",
        0,
        0,
        &[("foreign", None), ("foreign", Some(0)), ("other", Some(5))]
    ));
    assert!(market_trust(
        "owner",
        "owner",
        0,
        0,
        &[("owner", Some(2)), ("foreign", Some(1))]
    ));

    let reserved: &[u8] = b"agp_default_v2";
    let malformed: &[u8] = b"wrong";
    let good: &[u8] = b"agp_0123456789abcdef0123456789abcdef";
    let refs = [(reserved, 1), (good, 2), (malformed, 3), (reserved, 0)];
    assert_eq!(
        profile_first_invalid_reference(&refs, b"agp_", reserved),
        Some(2)
    );
    assert_eq!(
        profile_first_invalid_reference(&refs[..2], b"agp_", reserved),
        None
    );
    assert_eq!(
        profile_first_invalid_reference(&[(reserved, 0), (malformed, 3)], b"agp_", reserved),
        Some(0)
    );
    assert_eq!(
        reference_path("content.agent_profiles", Some(2)),
        ReferencePath::Indexed("content.agent_profiles", 2)
    );
    assert_eq!(
        reference_path("content.workspace_profiles", None),
        ReferencePath::Field("content.workspace_profiles")
    );
}
