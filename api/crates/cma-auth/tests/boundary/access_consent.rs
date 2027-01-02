use cma_auth::access_consent::*;

#[path = "consent_io.rs"]
mod io;

#[test]
fn direct_refusal_precedes_unique_authorized_alias_recovery() {
    let personal = ListedService {
        id: "live",
        slug: Some("other"),
        catalog_id: Some("official"),
        catalog_slug: Some("wanted"),
        source: Some("personal"),
        allowed: None,
        active: Some(true),
    };
    let entry = ListedService {
        id: "official",
        slug: Some("wanted"),
        ..personal
    };
    let inactive = ListedService {
        id: "inactive",
        slug: Some("wanted"),
        active: None,
        ..personal
    };
    let catalog = &[entry][..];
    for cache in [None, Some(catalog)] {
        assert_eq!(
            connection_choice(&[personal, inactive, entry], "wanted", cache, false),
            Lookup::Refuse
        );
        assert_eq!(
            connection_choice(
                &[
                    personal,
                    inactive,
                    ListedService {
                        id: "wanted",
                        ..entry
                    }
                ],
                "wanted",
                cache,
                false
            ),
            Lookup::Found {
                index: 2,
                id: "wanted",
                route_slug: Some("wanted")
            }
        );
    }
    assert_eq!(
        connection_choice(&[personal], "wanted", None, false),
        Lookup::ReadCatalog
    );
    assert_eq!(
        connection_choice(
            &[ListedService {
                catalog_id: None,
                ..personal
            }],
            "wanted",
            None,
            false
        ),
        Lookup::Refuse
    );
    let found = Lookup::Found {
        index: 0,
        id: "live",
        route_slug: Some("wanted"),
    };
    assert_eq!(
        connection_choice(&[personal], "wanted", Some(catalog), false),
        found
    );
    for invalid in [
        vec![],
        vec![entry, entry],
        vec![ListedService { id: "", ..entry }],
        vec![ListedService {
            id: "other",
            ..entry
        }],
        vec![ListedService {
            active: Some(false),
            ..entry
        }],
    ] {
        assert_eq!(
            connection_choice(&[personal], "wanted", Some(&invalid), false),
            Lookup::Refuse
        );
    }
    assert_eq!(
        connection_choice(&[personal, personal], "wanted", Some(catalog), true),
        Lookup::Refuse
    );
    for source in [Some("org"), Some("unknown"), None] {
        let org = ListedService { source, ..personal };
        assert_eq!(
            connection_choice(&[org], "wanted", Some(catalog), false),
            Lookup::Refuse
        );
        assert_eq!(
            connection_choice(&[org], "wanted", Some(catalog), true),
            found
        );
    }
    let authorized = ListedService {
        source: Some("org"),
        allowed: Some(true),
        ..personal
    };
    assert_eq!(
        connection_choice(&[authorized], "wanted", Some(catalog), false),
        found
    );
}

#[test]
fn first_unresolved_request_and_first_route_per_id_win() {
    let direct = ListedService {
        id: "same",
        slug: Some("mine"),
        catalog_id: Some("ref"),
        catalog_slug: Some("alias"),
        source: Some("personal"),
        allowed: None,
        active: Some(true),
    };
    let other = ListedService {
        id: "second",
        slug: None,
        catalog_id: None,
        ..direct
    };
    let catalog = &[ListedService {
        id: "ref",
        slug: Some("alias"),
        ..direct
    }][..];
    let rows = &[other, direct];
    assert_eq!(
        connection_plan(rows, &[], None, false),
        Err(GrantStop::Empty)
    );
    assert_eq!(
        connection_plan(rows, &["mine", "same", "lost", "alias"], None, false),
        Err(GrantStop::Refused(2))
    );
    assert_eq!(
        connection_plan(rows, &["mine", "alias", "lost"], None, false),
        Err(GrantStop::ReadCatalog)
    );
    assert_eq!(
        connection_plan(rows, &["mine", "alias", "lost"], Some(catalog), false),
        Err(GrantStop::Refused(2))
    );
    assert_eq!(
        connection_plan(
            rows,
            &["alias", "same", "second", "alias"],
            Some(catalog),
            false
        ),
        Ok(vec![(1, Some("alias")), (0, None)])
    );
    assert_eq!(
        connection_plan(rows, &["same", "alias"], Some(catalog), false),
        Ok(vec![(1, Some("mine"))])
    );
}

#[test]
fn every_uncovered_connection_must_have_a_name() {
    let mut need = vec![
        ("second".to_owned(), Some("two".to_owned())),
        ("first".to_owned(), Some("one".to_owned())),
        ("third".to_owned(), Some("two".to_owned())),
        ("opaque".to_owned(), None),
    ];
    let read = |all, ids: Option<&[String]>, rows: &[(String, Option<String>)]| {
        missing_names(true, all, ids, rows).map(|v| v.into_iter().cloned().collect::<Vec<_>>())
    };
    let ids = ["first".to_owned(), "opaque".to_owned()];
    assert_eq!(
        read(Some(false), Some(&ids), &need),
        Some(vec!["two".to_owned(), "two".to_owned()])
    );
    assert_eq!(read(Some(false), Some(&ids[..1]), &need), None);
    assert_eq!(read(Some(true), Some(&[]), &need), Some(vec![]));
    assert_eq!(read(Some(true), None, &need), None);
    assert_eq!(read(None, Some(&ids), &need), None);
    assert_eq!(missing_names(false, Some(true), Some(&ids), &need), None);
    assert_eq!(missing_names(false, None, None, &[]), Some(vec![]));
    need.reverse();
    assert_eq!(read(Some(false), Some(&[]), &need), None);
}

#[test]
fn key_and_new_grant_reviews_keep_their_refusal_order() {
    use ReviewAction::*;
    use ReviewPoint::*;
    for offered in [false, true] {
        for provider in [false, true] {
            assert_eq!(
                review_services(Start { offered, provider }),
                if offered && provider { ReadOwner } else { Skip }
            );
        }
    }
    for present in [false, true] {
        for same in [false, true] {
            for valid in [false, true] {
                assert_eq!(
                    review_services(Owner {
                        present,
                        same,
                        valid
                    }),
                    if present && same && valid {
                        CheckCredential
                    } else {
                        Unavailable
                    }
                );
            }
        }
    }
    for handle in [false, true] {
        for empty in [false, true] {
            assert_eq!(
                review_services(Requirements {
                    key: true,
                    handle,
                    empty
                }),
                ReadToken
            );
            assert_eq!(
                review_services(Requirements {
                    key: false,
                    handle,
                    empty
                }),
                if handle && !empty { ReadToken } else { Skip }
            );
        }
    }
    let owner = |handle, empty, live, selected| {
        review_services(Credential {
            handle,
            empty,
            live,
            selected,
        })
    };
    assert_eq!(owner(false, true, false, Some(false)), Unavailable);
    assert_eq!(owner(true, true, false, Some(true)), Unavailable);
    assert_eq!(owner(false, true, false, None), Skip);
    assert_eq!(owner(true, true, false, None), Skip);
    assert_eq!(owner(true, false, false, None), Unavailable);
    assert_eq!(owner(true, false, true, Some(true)), ReadConnections);
    assert_eq!(owner(true, false, true, None), ReadConnections);
    for (read, key, new) in [
        (ServiceRead::Granted, Compare, Compare),
        (ServiceRead::Unlisted, Propagate, Skip),
        (ServiceRead::Empty, Propagate, Skip),
        (ServiceRead::Failure, Propagate, Unavailable),
    ] {
        assert_eq!(review_services(Connections { key: true, read }), key);
        assert_eq!(review_services(Connections { key: false, read }), new);
    }
    for (missing, initial, final_action) in [
        (None, Renew, Unavailable),
        (Some(true), Renew, Name),
        (Some(false), Skip, Skip),
    ] {
        assert_eq!(
            review_services(Scope {
                key: false,
                renewed: false,
                missing
            }),
            initial
        );
        assert_eq!(
            review_services(Scope {
                key: false,
                renewed: true,
                missing
            }),
            final_action
        );
        assert_eq!(
            review_services(Scope {
                key: true,
                renewed: false,
                missing
            }),
            final_action
        );
    }
    for (offered, success, same, handle, expected) in [
        (false, false, false, false, Skip),
        (true, false, true, true, Unavailable),
        (true, true, false, true, Unavailable),
        (true, true, true, false, Unavailable),
        (true, true, true, true, Compare),
    ] {
        assert_eq!(
            review_services(Renewed {
                offered,
                success,
                same,
                handle
            }),
            expected
        );
    }
}
