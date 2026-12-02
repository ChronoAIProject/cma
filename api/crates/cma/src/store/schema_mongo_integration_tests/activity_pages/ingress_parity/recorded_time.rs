use super::*;

const FULL: &str = "";
const SUMMARY: &str = "&view=summary";

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn full_activity_page_recorded_time_contract() {
    recorded_time_contract(FULL).await;
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn summary_activity_page_recorded_time_contract() {
    recorded_time_contract(SUMMARY).await;
}

async fn recorded_time_contract(view: &str) {
    let (client, name) = database().await;
    let app = fixture(&client, &name, Router::new()).await;
    let db = client.database(&name);
    let collection = db.collection::<Document>(ACTIVITY);
    let whole_seconds = DateTime::now().timestamp_millis().div_euclid(1_000);
    let recorded = DateTime::from_millis((whole_seconds - 60) * 1_000);
    let millisecond = |offset| DateTime::from_millis(recorded.timestamp_millis() + offset);
    let time = |offset| millisecond(offset).try_to_rfc3339_string().unwrap();
    let fixtures = [
        document(3, recorded),
        document(6, recorded),
        document(9, millisecond(1)),
        document(12, millisecond(-1)),
        document(15, millisecond(2)),
    ]
    .map(|mut fixture| {
        fixture
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("detail")
            .unwrap()
            .insert("activity_channel", "cli");
        fixture
    });
    collection.insert_many(fixtures.clone()).await.unwrap();

    let filter = format!(
        "{ACTIVITY_PATH}?action=update&channel=cli&limit=1&recorded_from={}&recorded_before={}{view}",
        time(0),
        time(2),
    );
    let mut path = filter.clone();
    for (id, offset) in [(9, 1), (6, 0), (3, 0)] {
        let (status, _, page) = request(&app, "GET", &path, true, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        let event = row(id);
        let item = &items[0];
        assert_eq!(item["id"], event.id.0);
        assert_eq!(item["at"], event.at);
        assert_eq!(item["recorded_at"], time(offset));
        assert_ne!(item["at"], item["recorded_at"]);
        if view == FULL {
            assert_eq!(item["detail"]["resource_name"], "x".repeat(256));
        } else {
            assert!(item.get("detail").is_none());
        }
        if id == 3 {
            assert!(page["next"].is_null());
        } else {
            path = format!("{filter}&cursor={}", page["next"].as_str().unwrap());
        }
    }

    let exact = time(0);
    let seconds = exact.strip_suffix('Z').unwrap();
    let after = format!("{seconds}.000001Z");
    let later = format!("{seconds}.000002Z");
    for (from, before, expected_ids) in [
        (exact, after.clone(), vec![row(6).id.0, row(3).id.0]),
        (after.clone(), time(2), vec![row(9).id.0]),
        (after, later, Vec::new()),
    ] {
        let path = format!(
            "{ACTIVITY_PATH}?action=update&channel=cli&recorded_from={from}&recorded_before={before}{view}"
        );
        let (status, _, page) = request(&app, "GET", &path, true, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let ids = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids, expected_ids);
        assert!(page["next"].is_null());
    }

    for original in fixtures {
        assert!(original
            .get_document("record")
            .unwrap()
            .get("recorded_at")
            .is_none());
        let id = original.get_str("_id").unwrap();
        assert_eq!(
            collection.find_one(doc! {"_id":id}).await.unwrap(),
            Some(original)
        );
    }
    db.drop().await.unwrap();
}
