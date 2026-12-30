use cma_platform::profiles::store::ProfilePageRequest;
use cma_platform::profiles::{
    ProfileAdminQuery, ProfileAdminSummary, ProfileKind, ProfileVisibility,
};
use cma_types::SubjectId;

use cma_platform::profiles::operator_inventory::{admin_filter, assemble_page, selected_sources};
use mongodb::bson::doc;

#[test]
fn profile_inventory_filter_uses_exact_owner_visibility_and_cursor() {
    let query = ProfileAdminQuery {
        kind: None,
        visibility: Some(ProfileVisibility::Private),
        owner: Some(SubjectId("profile-owner".into())),
        page: ProfilePageRequest {
            limit: 20,
            cursor: Some("agp_after".into()),
        },
    };
    assert_eq!(
        admin_filter(&query),
        doc! {
            "record.internal": { "$ne": true },
            "owner": "profile-owner",
            "visibility": "private",
            "_id": { "$gt": "agp_after" },
        }
    );
}

fn inventory_row(kind: ProfileKind, id: &str) -> ProfileAdminSummary {
    ProfileAdminSummary {
        kind,
        id: id.into(),
        owner: SubjectId::new("owner-a"),
        name: "profile".into(),
        visibility: ProfileVisibility::Private,
        updated_at: "timestamp".into(),
        retired_at: None,
    }
}

#[test]
fn operator_inventory_keeps_stable_global_order_and_last_retained_cursor() {
    let input = [
        inventory_row(ProfileKind::Agent, "z"),
        inventory_row(ProfileKind::Workspace, "a"),
        inventory_row(ProfileKind::Sandbox, "a"),
        inventory_row(ProfileKind::Sandbox, "b"),
    ];
    let page = assemble_page(input.to_vec(), 2);
    assert_eq!(page.items, [input[1].clone(), input[2].clone()]);
    assert_eq!(page.next.as_deref(), Some("a"));

    let page = assemble_page(input.to_vec(), 4);
    assert_eq!(
        page.items
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "a", "b", "z"]
    );
    assert_eq!(page.next, None);
}

#[test]
fn operator_inventory_visits_the_selected_collections_in_order() {
    let all = ["agent", "workspace", "sandbox"];
    assert_eq!(selected_sources(None, all).collect::<Vec<_>>(), all);
    for (kind, name) in [
        (ProfileKind::Agent, "agent"),
        (ProfileKind::Workspace, "workspace"),
        (ProfileKind::Sandbox, "sandbox"),
    ] {
        assert_eq!(
            selected_sources(Some(kind), all).collect::<Vec<_>>(),
            [name]
        );
    }
}
