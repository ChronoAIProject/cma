use cma_usage::report_inventory_rules::{
    inventory_bytes_at, inventory_displayable_id, report_inventory_authority,
    report_inventory_conflict, report_inventory_filters, report_inventory_owner,
    report_inventory_page, report_inventory_page_conflict,
    report_inventory_runtime, report_inventory_search, report_inventory_status_filter,
    report_observation_page, InventoryPosition, InventoryRuntime,
};

#[test]
fn inventory_page_keeps_the_actual_owner_and_excludes_the_pinned_cursor() {
    let member = report_inventory_page("member", false, Some("other"), None, None).unwrap();
    assert_eq!(member.owner, Some("member"));
    assert_eq!(member.limit, 200);
    assert!(matches!(member.position, InventoryPosition::EntireScope));

    let admin = report_inventory_page("operator", true, None, None, Some("sbx_b")).unwrap();
    assert_eq!(admin.owner, None);
    assert!(matches!(admin.position, InventoryPosition::After("sbx_b")));

    assert!(report_inventory_page("owner", false, None, Some("sbx_b"), Some("sbx_b")).is_none());
    assert!(report_inventory_page("owner", false, None, Some("sbx_b"), Some("sbx_c")).is_none());
    let pinned =
        report_inventory_page("operator", true, Some("team"), Some("sbx_b"), Some("sbx_a"))
            .unwrap();
    assert_eq!(pinned.owner, Some("team"));
    assert!(matches!(pinned.position, InventoryPosition::Exact("sbx_b")));
}

#[test]
fn inventory_owner_and_observer_fence_preserve_actual_scope_and_revision() {
    assert!(report_inventory_conflict(
        "sbx_a",
        "owner",
        "sbx_a",
        "new-owner"
    ));
    assert!(!report_inventory_conflict(
        "sbx_a",
        "owner",
        "sbx_b",
        "new-owner"
    ));
    assert!(!report_inventory_conflict(
        "sbx_a", "owner", "sbx_a", "owner"
    ));
    assert!(report_inventory_owner("owner", "owner"));
    let live = ("sbx_a", "owner");
    assert!(report_inventory_page_conflict(
        &[("sbx_b", "other"), ("sbx_a", "old")],
        live,
    ));
    assert!(report_inventory_page_conflict(
        &[("sbx_a", "old"), ("sbx_a", "owner")],
        live,
    ));
    assert!(!report_inventory_page_conflict(
        &[("sbx_b", "other"), ("sbx_a", "owner")],
        live,
    ));
    assert!(!report_inventory_owner("owner", "new-owner"));
    let authority = report_inventory_authority("sbx_a", "owner", 37);
    assert_eq!(
        (authority.sandbox_id, authority.owner, authority.revision),
        ("sbx_a", "owner", 37)
    );
    let observer = report_observation_page(Some("sbx_9"));
    assert_eq!(
        (
            observer.after,
            observer.receipt,
            observer.released,
            observer.limit
        ),
        (
            Some("sbx_9"),
            "record.lifecycle.home.receipt",
            "record.lifecycle.home.released",
            200,
        )
    );
}

#[test]
fn inventory_search_keeps_name_raw_opaque_and_two_ended_identity_matches() {
    let id = b"sbx_0123456789abcdef0123456789AbCdEf";
    assert!(inventory_displayable_id(id));
    assert!(!inventory_displayable_id(
        b"sbx_0123456789abcdef0123456789AbCdEg"
    ));
    assert!(inventory_bytes_at(id, 4, b"0123"));
    assert!(!inventory_bytes_at(id, 35, b"ef"));
    assert!(report_inventory_search(id, b"database", b"data"));
    assert!(report_inventory_search(id, b"database", b"sbx_01234"));
    assert!(report_inventory_search(id, b"database", b"01234"));
    assert!(report_inventory_search(
        id,
        b"database",
        "sbx_0123456789…89AbCdEf".as_bytes()
    ));
    assert!(!report_inventory_search(
        id,
        b"database",
        "sbx_0123456789…89AbCdE0".as_bytes()
    ));
    assert!(!report_inventory_search(
        id,
        b"database",
        "sbx_012345678…89AbCdEf".as_bytes()
    ));
    assert!(!report_inventory_search(id, b"database", b"base"));
}

#[test]
fn inventory_filters_keep_unavailable_status_and_live_runtime_distinct() {
    assert!(report_inventory_status_filter(None, &[]));
    assert!(report_inventory_filters(
        Some("active"),
        &[Some("active")],
        "owner",
        Some("v1"),
        Some(InventoryRuntime { owner: "owner", current: Some("v1"), suspended: None }),
        b"sbx_a",
        b"lab",
        b"la",
    ));
    assert!(!report_inventory_filters(
        Some("active"),
        &[Some("active")],
        "owner",
        Some("v1"),
        Some(InventoryRuntime { owner: "foreign", current: Some("v1"), suspended: None }),
        b"sbx_a",
        b"lab",
        b"la",
    ));
    assert!(!report_inventory_status_filter(None, &[Some("active")]));
    assert!(report_inventory_status_filter(
        Some("active"),
        &[None, Some("active")]
    ));
    assert!(!report_inventory_status_filter(
        Some("active"),
        &[None, Some("paused")]
    ));
    assert!(report_inventory_runtime("owner", None, None));
    let live = || InventoryRuntime {
        owner: "owner",
        current: Some("running"),
        suspended: Some("recovery"),
    };
    assert!(report_inventory_runtime(
        "owner",
        Some("running"),
        Some(live())
    ));
    assert!(!report_inventory_runtime(
        "owner",
        Some("recovery"),
        Some(live())
    ));
    assert!(!report_inventory_runtime(
        "other",
        Some("running"),
        Some(live())
    ));
    let suspended = InventoryRuntime {
        owner: "owner",
        current: None,
        suspended: Some("recovery"),
    };
    assert!(report_inventory_runtime(
        "owner",
        Some("recovery"),
        Some(suspended)
    ));
}
