use cma_auth::access_renewal::*;

#[test]
fn renewal_respects_the_source_and_the_latest_owner() {
    assert_eq!(
        renewal_step(RenewalPoint::Conflict { attempts: 31 }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Conflict { attempts: 32 }),
        RenewalStep::Propagate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Clock {
            present: true,
            remaining_nanos: Some(60_000_000_000),
            renewable: true
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Clock {
            present: true,
            remaining_nanos: Some(60_000_000_000),
            renewable: false
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Clock {
            present: true,
            remaining_nanos: Some(60_000_000_001),
            renewable: true
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Clock {
            present: true,
            remaining_nanos: Some(0),
            renewable: false
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Clock {
            present: true,
            remaining_nanos: Some(1),
            renewable: false
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Clock {
            present: true,
            remaining_nanos: None,
            renewable: false
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Clock {
            present: false,
            remaining_nanos: None,
            renewable: true
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: true,
            renewable: false,
            provider: true,
            due: None
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: true,
            renewable: true,
            provider: false,
            due: None
        }),
        RenewalStep::Force
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: false,
            renewable: true,
            provider: true,
            due: None
        }),
        RenewalStep::CheckDue
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: false,
            renewable: true,
            provider: false,
            due: None
        }),
        RenewalStep::CheckDue
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: false,
            renewable: false,
            provider: true,
            due: Some(true)
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: false,
            renewable: true,
            provider: false,
            due: Some(true)
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: true,
            renewable: false,
            provider: true,
            due: Some(true)
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: true,
            renewable: true,
            provider: false,
            due: Some(false)
        }),
        RenewalStep::Force
    );
    assert_eq!(
        renewal_step(RenewalPoint::First { handle: false }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::First { handle: true }),
        RenewalStep::Force
    );
    assert_eq!(
        renewal_step(RenewalPoint::Refused {
            owner: false,
            same: false,
            renewable: true
        }),
        RenewalStep::WrongOwner
    );
    assert_eq!(
        renewal_step(RenewalPoint::Refused {
            owner: true,
            same: true,
            renewable: false
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Refused {
            owner: true,
            same: true,
            renewable: true
        }),
        RenewalStep::Force
    );
    assert_eq!(
        renewal_step(RenewalPoint::Refused {
            owner: true,
            same: false,
            renewable: false
        }),
        RenewalStep::Adopt
    );
    assert_eq!(
        renewal_step(RenewalPoint::Acquire {
            handle: true,
            off: None,
            forced: true,
            token: true
        }),
        RenewalStep::CheckOffer
    );
    assert_eq!(
        renewal_step(RenewalPoint::Acquire {
            handle: false,
            off: None,
            forced: false,
            token: true
        }),
        RenewalStep::Invalidate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Acquire {
            handle: false,
            off: None,
            forced: true,
            token: true
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Acquire {
            handle: true,
            off: Some(false),
            forced: true,
            token: true
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Acquire {
            handle: true,
            off: Some(true),
            forced: false,
            token: true
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Acquire {
            handle: false,
            off: Some(true),
            forced: false,
            token: true
        }),
        RenewalStep::Invalidate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Resolve {
            ended: true,
            token: true
        }),
        RenewalStep::Invalidate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Resolve {
            ended: false,
            token: true
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: true,
            advanced: false,
            failed: true,
            handle: true,
            off: None
        }),
        RenewalStep::Adopt
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: false,
            advanced: true,
            failed: true,
            handle: true,
            off: None
        }),
        RenewalStep::Adopt
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: false,
            advanced: false,
            failed: false,
            handle: true,
            off: None
        }),
        RenewalStep::Propagate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: false,
            advanced: false,
            failed: true,
            handle: false,
            off: None
        }),
        RenewalStep::Propagate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: false,
            advanced: false,
            failed: true,
            handle: true,
            off: None
        }),
        RenewalStep::CheckOffer
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: false,
            advanced: false,
            failed: true,
            handle: true,
            off: Some(false)
        }),
        RenewalStep::Propagate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: false,
            advanced: false,
            failed: false,
            handle: true,
            off: Some(true)
        }),
        RenewalStep::Propagate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: false,
            advanced: false,
            failed: true,
            handle: true,
            off: Some(true)
        }),
        RenewalStep::Adopt
    );
}

#[test]
fn only_the_live_holder_can_replace_the_generation() {
    assert_eq!(
        lease_update(false, true, true, None, (true, true), true, None),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, false, true, None, (true, true), true, None),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, true, false, None, (true, true), true, None),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, true, true, None, (false, false), true, None),
        LeaseUpdate::CheckExpiry
    );
    assert_eq!(
        lease_update(true, true, true, Some(true), (true, true), true, Some(true)),
        LeaseUpdate::Install
    );
    assert_eq!(
        lease_update(
            true,
            true,
            true,
            Some(true),
            (true, true),
            false,
            Some(true)
        ),
        LeaseUpdate::Handover
    );
    assert_eq!(
        lease_update(
            true,
            true,
            true,
            Some(true),
            (true, true),
            false,
            Some(false)
        ),
        LeaseUpdate::MissingToken
    );
    assert_eq!(
        lease_update(true, true, true, Some(true), (true, true), false, None),
        LeaseUpdate::Clear
    );
    assert_eq!(
        lease_update(false, true, true, Some(true), (true, true), true, None),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, false, true, Some(true), (true, true), true, None),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, true, false, Some(true), (true, true), true, None),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, true, true, Some(true), (false, true), true, None),
        LeaseUpdate::Exhausted
    );
    assert_eq!(
        lease_update(true, true, true, Some(true), (true, false), false, None),
        LeaseUpdate::Exhausted
    );
    assert_eq!(
        lease_update(true, true, true, Some(false), (false, false), true, None),
        LeaseUpdate::Lost
    );
}

#[test]
fn a_blank_refresh_value_yields_to_the_binding() {
    use cma_auth::person_access::Renewal;
    assert_eq!(renewal_source(Some(""), true), Renewal::Handle);
    assert_eq!(renewal_source(Some("credential"), true), Renewal::SignIn);
    assert_eq!(renewal_source(None, false), Renewal::Absent);
}

#[test]
fn a_startup_identity_requires_a_current_capture() {
    use cma_auth::person_access::AccessIdentity;
    let token = AccessIdentity::Token {
        generation: 1,
        access: &[1],
    };
    let later = AccessIdentity::Token {
        generation: 2,
        access: &[1],
    };
    assert!(startup_matches(
        "owner",
        "owner",
        "row",
        token,
        Some(("row", token))
    ));
    assert!(!startup_matches(
        "owner",
        "owner",
        "row",
        token,
        Some(("row", later))
    ));
    assert!(!startup_matches("owner", "owner", "row", token, None));
}

#[test]
fn empty_access_still_contradicts_a_grant_refusal() {
    let issued = Some("urn:ietf:params:oauth:token-type:access_token");
    for invalid in [(true, true), (false, false)] {
        assert!(!binding_evidence(
            200,
            Some(invalid),
            Some(true),
            issued,
            Some(300),
            false
        ));
        assert!(binding_evidence(
            400,
            Some(invalid),
            None,
            None,
            None,
            false
        ));
    }
    assert!(binding_evidence(
        200,
        Some((false, true)),
        Some(true),
        issued,
        Some(300),
        false
    ));
    assert!(!binding_evidence(
        200,
        Some((false, true)),
        Some(true),
        Some("other"),
        Some(300),
        false
    ));
    assert!(!binding_evidence(400, None, None, None, None, false));
}

#[test]
fn a_bad_lease_is_not_an_absent_lease() {
    assert_eq!(fencing_fields("", None, true), (false, None));
    assert_eq!(
        fencing_fields("row", Some(("", true)), false),
        (true, Some((false, true, false)))
    );
    assert_eq!(
        fencing_fields("row", Some(("holder", false)), true),
        (true, Some((true, false, true)))
    );
}
