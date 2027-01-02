use cma_auth::auth::owner_renewal_rules::{
    approval_bearer_route, live_approval_refusal_should_defer, may_renew_approved_scope,
    renewal_agent_is_original, renewal_approval_can_offer_agent, renewal_notice_visible,
    renewal_scope_covers, retain_renewal_approval_evidence, ApprovalBearerRoute,
    RenewalAgentLineage,
};

#[test]
fn approval_evidence_requires_exactly_one_parent_write() {
    use cma_auth::auth::owner_renewal_rules::renewal_parent_write_applied;
    assert!(renewal_parent_write_applied(1));
    assert!(!renewal_parent_write_applied(0));
    assert!(!renewal_parent_write_applied(2));
}

#[test]
fn same_scope_renewal_uses_either_maintenance_witness() {
    use cma_auth::auth::owner_renewal_rules::{renewal_continuation, RenewalContinuation::*};
    let api = Some(b"owner-api:fixture".as_slice());
    assert_eq!(renewal_continuation(api, true, false, false, None), Renew);
    assert_eq!(renewal_continuation(api, false, true, false, None), Renew);
    assert_eq!(renewal_continuation(api, false, false, true, None), Renew);
    assert_eq!(
        renewal_continuation(None, true, false, false, None),
        ReadMaintenance
    );
    assert_eq!(
        renewal_continuation(api, false, false, false, None),
        ReadMaintenance
    );
    assert_eq!(
        renewal_continuation(None, false, false, false, Some((true, false))),
        Renew
    );
    assert_eq!(
        renewal_continuation(None, false, false, false, Some((false, true))),
        Renew
    );
    assert_eq!(
        renewal_continuation(None, false, false, false, Some((false, false))),
        Ordinary
    );
}

#[test]
fn maintenance_revokes_only_the_exact_recorded_debt() {
    use cma_auth::auth::owner_renewal_rules::renewal_revocation_debt_is_retained;
    let retained = [("key-a", "first"), ("key-b", "second")];
    assert!(renewal_revocation_debt_is_retained(
        ("key-a", "first"),
        &retained
    ));
    assert!(!renewal_revocation_debt_is_retained(
        ("key-a", "second"),
        &retained
    ));
    assert!(!renewal_revocation_debt_is_retained(
        ("key-c", "first"),
        &retained
    ));
    assert!(!renewal_revocation_debt_is_retained(
        ("key-a", "first"),
        &[]
    ));
}

#[test]
fn a_live_read_refusal_defers_only_when_it_crosses_expiry() {
    use ApprovalBearerRoute::{Boundary, Expired, Live, Ordinary, Refused};
    for (route, expected) in [
        (Live, false),
        (Boundary, true),
        (Expired, true),
        (Ordinary, false),
        (Refused, false),
    ] {
        assert_eq!(live_approval_refusal_should_defer(route), expected);
    }
}

#[test]
fn only_a_matching_active_notice_is_visible() {
    assert!(renewal_notice_visible(true, Some(true)));
    assert!(!renewal_notice_visible(false, Some(true)));
    assert!(!renewal_notice_visible(true, Some(false)));
    assert!(!renewal_notice_visible(true, None));
}

#[test]
fn only_a_settled_api_approval_offers_its_agent() {
    let api = Some(b"owner-api:fixture".as_slice());
    assert!(renewal_approval_can_offer_agent(true, false, api));
    assert!(!renewal_approval_can_offer_agent(false, false, api));
    assert!(!renewal_approval_can_offer_agent(true, true, api));
    assert!(!renewal_approval_can_offer_agent(
        true,
        false,
        Some(b"personal:fixture")
    ));
    assert!(!renewal_approval_can_offer_agent(true, false, None));
}

#[test]
fn only_the_original_live_agent_can_renew() {
    let original = RenewalAgentLineage {
        agent: "agt_a",
        sandbox: "sbx_a",
        owner: "owner-a",
        created_at: "2026-12-01T12:00:00Z",
        conversation: Some("conversation-a"),
    };
    assert!(renewal_agent_is_original(true, false, original, original));
    assert!(!renewal_agent_is_original(false, false, original, original));
    assert!(!renewal_agent_is_original(true, true, original, original));
    for changed in [
        RenewalAgentLineage {
            agent: "agt_b",
            ..original
        },
        RenewalAgentLineage {
            sandbox: "sbx_b",
            ..original
        },
        RenewalAgentLineage {
            owner: "owner-b",
            ..original
        },
        RenewalAgentLineage {
            created_at: "2026-12-01T12:00:01Z",
            ..original
        },
        RenewalAgentLineage {
            conversation: Some("conversation-b"),
            ..original
        },
        RenewalAgentLineage {
            conversation: None,
            ..original
        },
    ] {
        assert!(!renewal_agent_is_original(true, false, original, changed));
    }
}

#[test]
fn evidence_keeps_current_and_pending_approval_ids() {
    use cma_auth::auth::owner_renewal_rules::retained_approval_positions;

    let pending = ["aar_pending".to_owned()];
    for (recorded, expected) in [
        (&[][..], &[][..]),
        (&["aar_current"][..], &[0][..]),
        (&["aar_old", "aar_pending"][..], &[1][..]),
        (&["aar_pending", "aar_old", "aar_current"][..], &[0, 2][..]),
        (&["aar_current", "aar_old", "aar_pending"][..], &[0, 2][..]),
    ] {
        assert_eq!(
            retained_approval_positions(recorded, Some("aar_current"), &pending),
            expected,
        );
    }
    assert!(retain_renewal_approval_evidence(
        "aar_current",
        Some("aar_current"),
        &pending
    ));
    assert!(retain_renewal_approval_evidence(
        "aar_pending",
        Some("aar_current"),
        &pending
    ));
    assert!(!retain_renewal_approval_evidence(
        "aar_old",
        Some("aar_current"),
        &pending
    ));
    assert!(!retain_renewal_approval_evidence("aar_old", None, &[]));
}

#[test]
fn owner_approval_expiry_is_exclusive() {
    use ApprovalBearerRoute::{Boundary, Expired, Live, Ordinary, Refused};
    let api = Some(b"owner-api:fixture".as_slice());
    for (now, expected) in [(1_799, Live), (1_800, Boundary), (1_801, Expired)] {
        assert_eq!(
            approval_bearer_route(api, Some(1_800), now, 1, 1, false, false),
            expected
        );
    }
    assert_eq!(
        approval_bearer_route(api, None, 1_801, 1, 1, false, false),
        Refused
    );
    assert_eq!(
        approval_bearer_route(api, Some(1_800), 1_801, 2, 1, false, false),
        Refused
    );
    assert_eq!(
        approval_bearer_route(api, Some(1_800), 1_801, 1, 1, true, false),
        Refused
    );
    assert_eq!(
        approval_bearer_route(api, Some(1_800), 1_801, 1, 1, false, true),
        Refused
    );
    assert_eq!(
        approval_bearer_route(Some(b"api:fixture"), Some(1_800), 1_801, 1, 1, false, false),
        Refused
    );
    assert_eq!(
        approval_bearer_route(Some(b"personal:fixture"), None, 1_801, 1, 1, false, false),
        Ordinary
    );
    assert_eq!(
        approval_bearer_route(None, None, 1_801, 1, 1, false, false),
        Ordinary
    );
}

#[test]
fn owner_renewal_authority_is_bound_to_current_account_and_consent() {
    let epoch = 1_800_000;
    let recorded = Some(Some(42));
    let widened = Some((42, 1_800_001));
    assert!(may_renew_approved_scope(
        epoch, true, None, recorded, widened
    ));
    assert!(!may_renew_approved_scope(
        epoch,
        true,
        None,
        recorded,
        Some((43, 1_700_000))
    ));
    assert!(!may_renew_approved_scope(
        epoch,
        true,
        Some(epoch),
        recorded,
        widened
    ));
    assert!(!may_renew_approved_scope(
        epoch, false, None, recorded, widened
    ));
    assert!(!may_renew_approved_scope(epoch, true, None, recorded, None));
    assert!(!may_renew_approved_scope(
        epoch,
        true,
        None,
        Some(None),
        Some((42, 1))
    ));
    assert!(may_renew_approved_scope(
        epoch,
        true,
        Some(epoch - 1),
        None,
        Some((42, epoch as u64))
    ));
    assert!(!may_renew_approved_scope(epoch, true, None, None, widened));
    assert!(!may_renew_approved_scope(
        0,
        true,
        None,
        None,
        Some((42, 0))
    ));
}

#[test]
fn owner_renewal_grants_cover_every_requested_service() {
    let required = ["service-a".to_owned(), "service-b".to_owned()];
    let coverage = [
        "service-b".to_owned(),
        "service-other".to_owned(),
        "service-a".to_owned(),
    ];
    let partial = ["service-a".to_owned(), "service-b-replacement".to_owned()];
    assert!(renewal_scope_covers(false, &required, &coverage));
    assert!(!renewal_scope_covers(false, &required, &partial));
    assert!(!renewal_scope_covers(false, &required, &[]));
    assert!(renewal_scope_covers(true, &required, &[]));
}

#[test]
fn hold_matches_only_its_original_generation_and_scope() {
    use cma_auth::auth::owner_renewal_rules::renewal_scope_matches;
    assert!(renewal_scope_matches((4, 2), (4, 2)));
    assert!(!renewal_scope_matches((4, 2), (5, 2)));
    assert!(!renewal_scope_matches((4, 2), (4, 3)));
}

#[test]
fn an_owner_wake_invalidates_an_earlier_retry_claim() {
    use cma_auth::auth::owner_renewal_rules::renewal_wake_is_current;
    assert!(renewal_wake_is_current(0, 0));
    assert!(!renewal_wake_is_current(0, 1));
    assert!(renewal_wake_is_current(121, 121));
}

#[test]
fn renewal_notice_has_a_seven_day_boundary_and_scope_override() {
    use cma_auth::auth::owner_renewal_rules::renewal_notice_due;
    assert!(!renewal_notice_due(true, false, Some(604_801), 0));
    assert!(renewal_notice_due(true, false, Some(604_801), 1));
    assert!(renewal_notice_due(true, true, Some(604_801), 0));
    assert!(!renewal_notice_due(false, true, Some(604_801), 1));
    assert!(!renewal_notice_due(true, false, None, 1));
    assert!(renewal_notice_due(true, true, None, 1));
}

#[test]
fn hold_delays_grow_and_notification_is_emitted_once() {
    use cma_auth::auth::owner_renewal_rules::{next_renewal_hold, RenewalHold};
    assert_eq!(
        next_renewal_hold(None, false, 10),
        RenewalHold {
            failures: 1,
            retry_at_ms: 60_010,
            notice: false,
            append_notice: false
        }
    );
    assert_eq!(
        next_renewal_hold(Some((1, false)), true, 20),
        RenewalHold {
            failures: 2,
            retry_at_ms: 120_020,
            notice: true,
            append_notice: true
        }
    );
    assert_eq!(
        next_renewal_hold(Some((2, true)), false, 30).retry_at_ms,
        300_030
    );
    assert_eq!(
        next_renewal_hold(Some((3, true)), true, 40),
        RenewalHold {
            failures: 4,
            retry_at_ms: 900_040,
            notice: true,
            append_notice: false
        }
    );
    assert_eq!(
        next_renewal_hold(Some((i64::MAX, true)), true, i64::MAX).retry_at_ms,
        i64::MAX
    );
}

#[test]
fn approval_evidence_uses_only_independent_credentials() {
    use cma_auth::auth::owner_renewal_rules::should_read_approval_consent;
    assert!(!should_read_approval_consent::<u64>(None));
    assert!(should_read_approval_consent::<u64>(Some(None)));
    assert!(should_read_approval_consent(Some(Some(7u64))));
}

#[test]
fn unavailable_token_requires_confirmed_owner_absence() {
    use cma_auth::auth::owner_renewal_rules::renewal_token_unavailable_requires_approval;
    assert!(renewal_token_unavailable_requires_approval(Some(false)));
    assert!(!renewal_token_unavailable_requires_approval(Some(true)));
    assert!(!renewal_token_unavailable_requires_approval(None));
}

#[test]
fn wake_reports_only_incomplete_attempts() {
    use cma_auth::auth::owner_renewal_rules::renewal_wake_needs_log;
    assert!(!renewal_wake_needs_log::<u64, u64>(Ok(Ok(()))));
    assert!(renewal_wake_needs_log::<u64, u64>(Ok(Err(17))));
    assert!(renewal_wake_needs_log::<u64, u64>(Err(19)));
}

#[test]
fn consent_evidence_preserves_the_exact_available_value() {
    use cma_auth::auth::owner_renewal_rules::observed_renewal_consent;
    assert_eq!(observed_renewal_consent(Ok(Some(17u64))), Some(17));
    assert_eq!(observed_renewal_consent::<u64>(Ok(None)), None);
    assert_eq!(observed_renewal_consent::<u64>(Err(())), None);
}
