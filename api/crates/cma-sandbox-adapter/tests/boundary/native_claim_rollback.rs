use cma_sandbox_adapter::native_claim_rollback_policy::*;

#[test]
fn native_claim_rollback_checks_all_finality_witnesses() {
    assert!(claim_rollback_member_matches("member", "member"));
    assert!(!claim_rollback_member_matches("member", "foreign"));
    let members = [("member", "old-uid"), ("other", "expected-uid")];
    assert!(claim_rollback_has_member(&members, "member", None));
    assert!(!claim_rollback_has_member(
        &members,
        "member",
        Some("expected-uid")
    ));
    let members = [members[0], members[1], ("member", "expected-uid")];
    assert!(claim_rollback_has_member(
        &members,
        "member",
        Some("expected-uid")
    ));
    assert!(claim_rollback_member_owner(
        "SandboxClaim",
        "claim",
        "claim"
    ));
    assert!(!claim_rollback_member_owner(
        "SandboxClaim",
        "foreign",
        "claim"
    ));
    assert!(!claim_rollback_member_owner("Sandbox", "claim", "claim"));
    let owners = [("Sandbox", "claim"), ("SandboxClaim", "other")];
    assert!(!claim_rollback_has_claim_owner(&owners, "claim"));
    let owners = [owners[0], owners[1], ("SandboxClaim", "claim")];
    assert!(claim_rollback_has_claim_owner(&owners, "claim"));
    assert!(!claim_rollback_member_blocks(
        Some("ns"),
        "ns",
        "other",
        "claim",
        false,
        false
    ));
    assert!(claim_rollback_member_blocks(
        None, "ns", "other", "claim", false, false
    ));
    assert!(claim_rollback_member_blocks(
        Some("foreign"),
        "ns",
        "other",
        "claim",
        false,
        false
    ));
    assert!(claim_rollback_member_blocks(
        Some("ns"),
        "ns",
        "claim",
        "claim",
        false,
        false
    ));
    assert!(claim_rollback_member_blocks(
        Some("ns"),
        "ns",
        "other",
        "claim",
        true,
        false
    ));
    assert!(claim_rollback_member_blocks(
        Some("ns"),
        "ns",
        "other",
        "claim",
        false,
        true
    ));
    assert!(claim_rollback_refusal_matches(false, false, false));
    assert!(!claim_rollback_refusal_matches(true, false, false));
    assert!(!claim_rollback_refusal_matches(false, true, false));
    assert!(!claim_rollback_refusal_matches(false, false, true));
    assert!(claim_rollback_subject_matches(
        ("subject", 4),
        ("subject", 4)
    ));
    assert!(!claim_rollback_subject_matches(
        ("subject", 4),
        ("foreign", 4)
    ));
    assert!(!claim_rollback_subject_matches(
        ("subject", 4),
        ("subject", 5)
    ));
}
