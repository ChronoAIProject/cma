include!("fake_cma.rs");

#[cfg(test)]
mod contract {
    use super::*;
    use axum::{body::to_bytes, extract::Query};
    use serde_json::Value;

    async fn value(response: Response) -> Value {
        serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap()
    }

    async fn put(state: &StateData, id: &str, version: Option<u64>, expiry: i64) -> Response {
        super::put_record(
            State(state.clone()),
            Path(id.to_owned()),
            format!("/api/v1/gateway/interaction-records/{id}")
                .parse()
                .unwrap(),
            Ok(Json(PutRequest {
                owner: "owner-a".into(),
                blob: STANDARD.encode(b"synthetic record"),
                expected_version: version,
                expires_at: Some(expiry),
            })),
        )
        .await
    }

    #[tokio::test]
    async fn interaction_writes_require_the_exact_current_version() {
        let state = StateData::new(false);
        let expiry = time::OffsetDateTime::now_utc().unix_timestamp() + 3600;
        assert_eq!(put(&state, "record", Some(0), expiry).await.status(), 409);
        assert_eq!(
            value(put(&state, "record", None, expiry).await).await["version"],
            1
        );
        assert_eq!(put(&state, "record", None, expiry).await.status(), 409);
        assert_eq!(put(&state, "record", Some(0), expiry).await.status(), 409);
        assert_eq!(
            value(put(&state, "record", Some(1), expiry).await).await["version"],
            2
        );
        assert_eq!(put(&state, "record", Some(1), expiry).await.status(), 409);
        assert_eq!(state.records.lock().unwrap()["record"].version, 2);
    }

    #[tokio::test]
    async fn interaction_expiry_is_validated_and_expired_reads_are_hidden() {
        let state = StateData::new(false);
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        for expiry in [now - 1, now + 8 * 86400] {
            assert_eq!(put(&state, "record", None, expiry).await.status(), 400);
        }
        assert_eq!(put(&state, "record", None, now + 3600).await.status(), 200);
        assert_eq!(
            get_record(State(state.clone()), Path("record".into()))
                .await
                .status(),
            200
        );
        let response = value(get_record(State(state.clone()), Path("record".into())).await).await;
        assert_eq!(response["record_id"], "record");
        assert_eq!(response["owner"], "owner-a");
        assert_eq!(response["version"], 1);
        assert_eq!(
            STANDARD.decode(response["blob"].as_str().unwrap()).unwrap(),
            b"synthetic record"
        );
        Arc::make_mut(state.records.lock().unwrap().get_mut("record").unwrap()).expires_at =
            Some(now - 1);
        assert_eq!(
            get_record(State(state), Path("record".into()))
                .await
                .status(),
            404
        );
    }

    #[tokio::test]
    async fn interaction_pages_filter_owner_expiry_and_channel_records() {
        let state = StateData::new(false);
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        for (id, owner, expiry) in [
            ("a", "owner-a", Some(now + 3600)),
            ("b", "owner-b", Some(now + 3600)),
            ("c", "owner-a", Some(now + 3600)),
            ("d", "owner-a", Some(now - 1)),
            ("e", "owner-a", None),
            ("f", "owner-a", Some(now + 3600)),
        ] {
            state.records.lock().unwrap().insert(
                id.into(),
                Arc::new(Stored {
                    owner: owner.into(),
                    blob: vec![],
                    version: 1,
                    expires_at: expiry,
                }),
            );
        }
        let mut query = BTreeMap::from([
            ("owner".into(), "owner-a".into()),
            ("limit".into(), "2".into()),
        ]);
        let uri = "/api/v1/gateway/interaction-records"
            .parse::<axum::http::Uri>()
            .unwrap();
        let first =
            value(list_records(State(state.clone()), uri.clone(), Query(query.clone())).await)
                .await;
        assert_eq!(
            first["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["record_id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert_eq!(first["next_after"], "c");
        query.insert("after".into(), first["next_after"].as_str().unwrap().into());
        let second = value(list_records(State(state.clone()), uri, Query(query)).await).await;
        assert_eq!(second["items"].as_array().unwrap().len(), 1);
        assert_eq!(second["items"][0]["record_id"], "f");
        assert!(second["next_after"].is_null());
        let channel = value(
            list_records(
                State(state),
                "/api/v1/gateway/channel-records".parse().unwrap(),
                Query(BTreeMap::new()),
            )
            .await,
        )
        .await;
        assert_eq!(channel["items"].as_array().unwrap().len(), 1);
        assert_eq!(channel["items"][0]["record_id"], "e");
    }
}
