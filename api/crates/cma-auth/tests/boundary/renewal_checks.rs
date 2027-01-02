use cma_auth::renewal_checks::*;

#[test]
fn each_read_precedes_inspection_and_each_claim_requires_a_won_write() {
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: false,
            generation: true,
            first: false,
            due: None,
            tokens: false,
            had_handle: true,
            handle: Some(true),
            lease: Some(Some(true))
        }),
        LeaseStep::Adopt
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: false,
            first: false,
            due: None,
            tokens: true,
            had_handle: true,
            handle: None,
            lease: Some(Some(true))
        }),
        LeaseStep::Adopt
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: false,
            due: None,
            tokens: false,
            had_handle: true,
            handle: Some(true),
            lease: Some(Some(true))
        }),
        LeaseStep::CheckDue
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: false,
            due: Some(false),
            tokens: false,
            had_handle: true,
            handle: Some(true),
            lease: Some(Some(true))
        }),
        LeaseStep::Adopt
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: true,
            due: Some(false),
            tokens: true,
            had_handle: true,
            handle: Some(true),
            lease: None
        }),
        LeaseStep::Write
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: true,
            due: None,
            tokens: true,
            had_handle: true,
            handle: Some(true),
            lease: Some(None)
        }),
        LeaseStep::CheckExpiry
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: true,
            due: None,
            tokens: true,
            had_handle: true,
            handle: Some(false),
            lease: Some(Some(true))
        }),
        LeaseStep::Reject
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: false,
            due: Some(true),
            tokens: true,
            had_handle: true,
            handle: None,
            lease: Some(Some(true))
        }),
        LeaseStep::Reject
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: false,
            due: Some(true),
            tokens: true,
            had_handle: false,
            handle: Some(true),
            lease: Some(Some(true))
        }),
        LeaseStep::Reject
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: false,
            due: Some(true),
            tokens: true,
            had_handle: false,
            handle: None,
            lease: None
        }),
        LeaseStep::Write
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: false,
            due: Some(true),
            tokens: true,
            had_handle: true,
            handle: Some(true),
            lease: Some(Some(false))
        }),
        LeaseStep::Write
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: false,
            due: Some(true),
            tokens: true,
            had_handle: true,
            handle: Some(true),
            lease: Some(None)
        }),
        LeaseStep::CheckExpiry
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: false,
            due: Some(true),
            tokens: true,
            had_handle: true,
            handle: Some(true),
            lease: Some(Some(true))
        }),
        LeaseStep::Wait
    );
    assert_eq!(
        lease_step(LeasePoint::Written { replaced: false }),
        LeaseStep::Wait
    );
    assert_eq!(
        lease_step(LeasePoint::Written { replaced: true }),
        LeaseStep::Owned
    );
    assert_eq!(
        lease_step(LeasePoint::Row {
            incarnation: true,
            generation: true,
            first: false,
            due: Some(true),
            tokens: false,
            had_handle: true,
            handle: Some(true),
            lease: None
        }),
        LeaseStep::Reject
    );
}

#[test]
fn release_needs_the_original_generation_incarnation_and_holder() {
    assert!(lease_matches(true, true, true));
    assert!(!lease_matches(false, true, true));
    assert!(!lease_matches(true, false, true));
    assert!(!lease_matches(true, true, false));
}

#[test]
fn a_live_token_requires_the_original_expiry_only_in_exact_mode() {
    assert_eq!(
        custody_step(CustodyPoint::Selected { token: false }),
        CustodyStep::Missing
    );
    assert_eq!(
        custody_step(CustodyPoint::Selected { token: true }),
        CustodyStep::Read
    );
    assert_eq!(custody_step(CustodyPoint::Missing), CustodyStep::Missing);
    assert_eq!(
        custody_step(CustodyPoint::Row {
            owner: false,
            incarnation: true,
            generation: true,
            token: Some((true, true)),
            exact: true,
            live: None
        }),
        CustodyStep::Changed
    );
    assert_eq!(
        custody_step(CustodyPoint::Row {
            owner: true,
            incarnation: false,
            generation: true,
            token: Some((true, true)),
            exact: true,
            live: None
        }),
        CustodyStep::Changed
    );
    assert_eq!(
        custody_step(CustodyPoint::Row {
            owner: true,
            incarnation: true,
            generation: false,
            token: Some((true, true)),
            exact: true,
            live: None
        }),
        CustodyStep::Changed
    );
    assert_eq!(
        custody_step(CustodyPoint::Row {
            owner: true,
            incarnation: true,
            generation: true,
            token: None,
            exact: true,
            live: None
        }),
        CustodyStep::Changed
    );
    assert_eq!(
        custody_step(CustodyPoint::Row {
            owner: true,
            incarnation: true,
            generation: true,
            token: Some((false, true)),
            exact: true,
            live: None
        }),
        CustodyStep::Changed
    );
    assert_eq!(
        custody_step(CustodyPoint::Row {
            owner: true,
            incarnation: true,
            generation: true,
            token: Some((true, false)),
            exact: true,
            live: None
        }),
        CustodyStep::CheckExpiry
    );
    assert_eq!(
        custody_step(CustodyPoint::Row {
            owner: true,
            incarnation: true,
            generation: true,
            token: Some((true, true)),
            exact: false,
            live: Some(false)
        }),
        CustodyStep::Changed
    );
    assert_eq!(
        custody_step(CustodyPoint::Row {
            owner: true,
            incarnation: true,
            generation: true,
            token: Some((true, true)),
            exact: true,
            live: Some(true)
        }),
        CustodyStep::Retain
    );
    assert_eq!(
        custody_step(CustodyPoint::Row {
            owner: true,
            incarnation: true,
            generation: true,
            token: Some((true, false)),
            exact: false,
            live: Some(true)
        }),
        CustodyStep::Retain
    );
    assert_eq!(
        custody_step(CustodyPoint::Row {
            owner: true,
            incarnation: true,
            generation: true,
            token: Some((true, false)),
            exact: true,
            live: Some(true)
        }),
        CustodyStep::Changed
    );
}

#[test]
fn the_media_type_begins_with_the_whole_prefix_after_horizontal_space() {
    for text in [
        &b"multipart/"[..],
        b"MuLTiPaRT/x ",
        b" \t multipart/mixed",
        b"\tMULTIPART/",
    ] {
        assert!(multipart_prefix(text));
    }
    for text in [
        &b""[..],
        b" ",
        b"multipart",
        b"multipart:",
        b"xmultipart/",
        b"multi part/",
    ] {
        assert!(!multipart_prefix(text));
    }
    for position in 0..10 {
        for byte in [b'\t'].into_iter().chain(32..=126) {
            let mut value = *b"multipart/";
            value[position] = byte;
            assert_eq!(
                multipart_prefix(&value),
                value.eq_ignore_ascii_case(b"multipart/")
            );
        }
    }
}

#[test]
fn lease_and_cookie_stop_being_live_at_the_exact_deadline() {
    use cma_auth::access_renewal::{lease_update, LeaseUpdate};
    use cma_auth::rules::browser_expiry_is_live;
    for (remaining, claim, finish, custody) in [
        (
            None,
            LeaseStep::Write,
            LeaseUpdate::Lost,
            CustodyStep::Changed,
        ),
        (
            Some(0),
            LeaseStep::Write,
            LeaseUpdate::Lost,
            CustodyStep::Changed,
        ),
        (
            Some(1),
            LeaseStep::Wait,
            LeaseUpdate::Install,
            CustodyStep::Retain,
        ),
    ] {
        let live = Some(browser_expiry_is_live(remaining));
        assert_eq!(
            lease_step(LeasePoint::Row {
                incarnation: true,
                generation: true,
                first: true,
                due: None,
                tokens: true,
                had_handle: false,
                handle: None,
                lease: Some(live),
            }),
            claim
        );
        assert_eq!(
            lease_update(true, true, true, live, (true, true), true, None),
            finish
        );
        for exact in [false, true] {
            assert_eq!(
                custody_step(CustodyPoint::Row {
                    owner: true,
                    incarnation: true,
                    generation: true,
                    token: Some((true, true)),
                    exact,
                    live,
                }),
                custody
            );
        }
    }
}
