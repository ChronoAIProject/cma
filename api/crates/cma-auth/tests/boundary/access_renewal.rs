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
            expired: false,
            near: true,
            renewable: true
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Clock {
            present: true,
            expired: false,
            near: true,
            renewable: false
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: false,
            renewable: false,
            provider: true,
            due: true
        }),
        RenewalStep::Ordinary
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: false,
            renewable: true,
            provider: false,
            due: true
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: true,
            renewable: false,
            provider: true,
            due: true
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Start {
            forced: true,
            renewable: true,
            provider: false,
            due: false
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
            off: true,
            forced: false,
            token: true
        }),
        RenewalStep::Skip
    );
    assert_eq!(
        renewal_step(RenewalPoint::Acquire {
            handle: false,
            off: true,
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
            replaced: false,
            advanced: false,
            failed: false,
            handle: true,
            off: true
        }),
        RenewalStep::Propagate
    );
    assert_eq!(
        renewal_step(RenewalPoint::Reread {
            replaced: false,
            advanced: false,
            failed: true,
            handle: true,
            off: true
        }),
        RenewalStep::Adopt
    );
}

#[test]
fn only_the_live_holder_can_replace_the_generation() {
    assert_eq!(
        lease_update(true, true, true, true, (true, true), true, Some(true)),
        LeaseUpdate::Install
    );
    assert_eq!(
        lease_update(true, true, true, true, (true, true), false, Some(true)),
        LeaseUpdate::Handover
    );
    assert_eq!(
        lease_update(true, true, true, true, (true, true), false, Some(false)),
        LeaseUpdate::MissingToken
    );
    assert_eq!(
        lease_update(true, true, true, true, (true, true), false, None),
        LeaseUpdate::Clear
    );
    assert_eq!(
        lease_update(false, true, true, true, (true, true), true, None),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, false, true, true, (true, true), true, None),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, true, false, true, (true, true), true, None),
        LeaseUpdate::Lost
    );
    assert_eq!(
        lease_update(true, true, true, true, (false, true), true, None),
        LeaseUpdate::Exhausted
    );
    assert_eq!(
        lease_update(true, true, true, true, (true, false), false, None),
        LeaseUpdate::Exhausted
    );
    assert_eq!(
        lease_update(true, true, true, false, (false, false), true, None),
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
