use cma_auth::access_consent::*;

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
