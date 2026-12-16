use super::*;
use layer2_core::{Authorization, Caller, Capability};

fn caller(capabilities: &[Capability]) -> Caller {
    Caller::new(
        SubjectId("operator".into()),
        Authorization::new(capabilities.iter().copied()),
    )
}

fn ids(page: &FilterOptions) -> Vec<&str> {
    page.items.iter().map(|item| item.value.as_str()).collect()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_options_merge_directory_and_retained_owners_under_current_authority() {
    use Capability::{ReadAllSandboxes, ReadUserDirectory};
    let store = fixture().await;
    let service = MetricsService::new(store.clone());
    let admin = caller(&[ReadAllSandboxes, ReadUserDirectory]);
    let sandbox_only = caller(&[ReadAllSandboxes]);
    let owners = query(OptionKind::Owner);
    store.collection("users").insert_many([
        doc! {"_id":"user-5","display_name":"Casey [Lab]"},
        doc! {"_id":"user-1","display_name":"Alex [Lab]","first_seen_at":"2026-11-02T12:30:00Z"},
        doc! {"_id":"user-3","display_name":null},
        doc! {"_id":"user-4","display_name":"Bailey [Lab]"},
        doc! {"_id":"user-0","display_name":"Alex [Lab]","first_seen_at":"2026-11-01T12:30:00Z"},
    ]).await.unwrap();
    let directory = service.options(&admin, owners.clone()).await.unwrap();
    assert_eq!(
        ids(&directory),
        ["user-0", "user-1", "user-3", "user-4", "user-5"]
    );
    assert!(service
        .options(&sandbox_only, owners.clone())
        .await
        .unwrap()
        .items
        .is_empty());
    assert!(matches!(
        service
            .options(&caller(&[ReadUserDirectory]), owners.clone())
            .await,
        Err(MetricsError::Forbidden)
    ));

    let rows: Vec<_> = [5, 1, 2, 1]
        .into_iter()
        .enumerate()
        .map(|(i, owner)| {
            let mut row = state(i, now() - 60);
            row.owner = SubjectId(format!("user-{owner}"));
            row
        })
        .collect();
    seed(&store, &rows).await;
    let mut page_query = OptionQuery {
        limit: Some(2),
        ..owners.clone()
    };
    let first = service.options(&admin, page_query.clone()).await.unwrap();
    assert_eq!(ids(&first), ["user-0", "user-1"]);
    assert_eq!(
        first.items[0].disambiguator.as_deref(),
        Some("Joined 2026-11-01")
    );
    assert_eq!(
        first.items[1].disambiguator.as_deref(),
        Some("Joined 2026-11-02")
    );
    page_query.cursor = Some(first.next.unwrap());
    let revoked = service
        .options(&sandbox_only, page_query.clone())
        .await
        .unwrap();
    assert_eq!(ids(&revoked), ["user-2", "user-5"]);
    assert!(revoked.next.is_none());
    let second = service.options(&admin, page_query.clone()).await.unwrap();
    assert_eq!(ids(&second), ["user-2", "user-3"]);
    assert!(second
        .items
        .iter()
        .all(|item| item.label == "Unnamed owner"));
    assert_ne!(second.items[0].disambiguator, second.items[1].disambiguator);
    page_query.cursor = Some(second.next.unwrap());
    let last = service.options(&admin, page_query).await.unwrap();
    assert_eq!(ids(&last), ["user-4", "user-5"]);
    assert!(last.next.is_none());

    let search = OptionQuery {
        search: " [laB] ".into(),
        limit: Some(2),
        ..owners.clone()
    };
    let matches = service.options(&admin, search.clone()).await.unwrap();
    assert_eq!(ids(&matches), ["user-0", "user-1"]);
    let next = OptionQuery {
        cursor: Some(matches.next.unwrap()),
        ..search.clone()
    };
    assert_eq!(
        ids(&service.options(&admin, next.clone()).await.unwrap()),
        ["user-4", "user-5"]
    );
    assert_eq!(
        ids(&service.options(&sandbox_only, next).await.unwrap()),
        ["user-5"]
    );
    assert_eq!(
        ids(&service.options(&sandbox_only, search).await.unwrap()),
        ["user-1", "user-5"]
    );

    for (id, label, retained) in [
        ("user-0", "Alex [Lab]", false),
        ("user-1", "Alex [Lab]", true),
        ("user-2", "Unnamed owner", true),
        ("user-3", "Unnamed owner", false),
    ] {
        let selected = OptionQuery {
            selected: Some(id.into()),
            ..owners.clone()
        };
        let exact = service.options(&admin, selected.clone()).await.unwrap();
        assert_eq!(ids(&exact), [id]);
        assert_eq!(exact.items[0].label, label);
        assert!(exact.items[0].disambiguator.is_none());
        assert!(exact.next.is_none());
        let restricted = service.options(&sandbox_only, selected).await.unwrap();
        assert_eq!(restricted.items.len(), usize::from(retained));
    }
    let absent = OptionQuery {
        selected: Some("absent".into()),
        ..owners
    };
    assert!(service
        .options(&admin, absent)
        .await
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        store
            .collection(JOBS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    store.db.drop().await.unwrap();
}
