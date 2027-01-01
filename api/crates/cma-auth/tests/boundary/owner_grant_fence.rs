use cma_auth::owner_grant_fence::*;

fn observation<'a>(
    subject: &'a str,
    incarnation: &'a str,
    generation: u64,
    token: &'a str,
    remaining_nanos: Option<u128>,
) -> OwnerGrantObservation<'a> {
    OwnerGrantObservation {
        subject,
        incarnation,
        generation,
        credential: Some(OwnerGrantCredential {
            access_token: token,
            remaining_nanos,
        }),
    }
}

#[test]
fn owner_grant_standing_checks_erasure_and_preserves_errors() {
    assert_eq!(owner_grant_standing::<&str>(Ok(false)), Ok(true));
    assert_eq!(owner_grant_standing::<&str>(Ok(true)), Ok(false));
    assert_eq!(
        owner_grant_standing(Err("standing read failed")),
        Err("standing read failed")
    );
}

#[test]
fn owner_grant_opening_requires_owner_and_nonblank_live_custody() {
    let open = observation("owner", "incarnation", 7, "fixture", Some(1));
    let fence = open_owner_grant("owner", &open, "fixture").unwrap();
    assert_eq!(
        (
            fence.owner,
            fence.token,
            fence.incarnation,
            fence.generation
        ),
        ("owner", "fixture", "incarnation", 7)
    );
    assert!(open_owner_grant("other", &open, "fixture").is_none());
    assert!(open_owner_grant("owner", &open, "wrong").is_none());
    for remaining in [Some(0), None] {
        let expired = observation("owner", "incarnation", 7, "fixture", remaining);
        assert!(open_owner_grant("owner", &expired, "fixture").is_none());
    }
    let blank = observation("owner", "incarnation", 7, "\u{2003}", Some(1));
    assert!(open_owner_grant("owner", &blank, "\u{2003}").is_none());
    assert!(!owner_grant_credential_matches(&None, "fixture"));
}

#[test]
fn owner_grant_publication_requires_same_incarnation_and_generation() {
    let before = observation("owner", "old", 7, "fixture", Some(1));
    let fence = open_owner_grant("owner", &before, "fixture").unwrap();
    assert_eq!(
        publish_owner_grant(&fence, Some(&before), Some("provider version")),
        Some(("provider version", 7))
    );
    assert_eq!(publish_owner_grant::<u8>(&fence, Some(&before), None), None);
    assert_eq!(
        publish_owner_grant(&fence, None, Some("provider version")),
        None
    );
    for after in [
        observation("owner", "old", 8, "fixture", Some(1)),
        observation("owner", "new", 7, "fixture", Some(1)),
        observation("other", "old", 7, "fixture", Some(1)),
        observation("owner", "old", 7, "other-token", Some(1)),
        observation("owner", "old", 7, "fixture", Some(0)),
    ] {
        assert_eq!(
            publish_owner_grant(&fence, Some(&after), Some("provider version")),
            None
        );
    }
}
