use super::*;
use crate::store::agent_log::read_entry;
use axum::body::to_bytes;

const LIMIT: usize = 4 * 1024 * 1024;

fn padding(title: String) -> AgentLogKind {
    AgentLogKind::ToolCallStarted {
        call_id: "padding".into(),
        title,
        kind: "other".into(),
        status: "completed".into(),
    }
}

async fn sizes(fixture: &Fixture) -> (usize, usize) {
    let mut json = 0;
    let mut bson = 0;
    for seq in START..=fixture.agent.conversation.last_seq {
        let row = fixture
            .store
            .agent_log
            .find_one(doc! {"agent_id": fixture.agent.id.as_str(), "seq": seq as i64})
            .await
            .unwrap()
            .unwrap();
        json += serde_json::to_vec(&read_entry(&row).unwrap())
            .unwrap()
            .len();
        if seq < fixture.answer {
            bson += mongodb::bson::serialize_to_vec(&row).unwrap().len();
        }
    }
    (json, bson)
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn legacy_fallback_enforces_the_exact_serialized_evidence_limit() {
    for budget in [LIMIT - 1, LIMIT, LIMIT + 1] {
        let fixture = Fixture::new(5, 1, 0).await;
        let sequence = START + 2;
        fixture.replace(sequence, padding(String::new())).await;
        let (base, _) = sizes(&fixture).await;
        let extra = budget - base;
        // Escaping newlines grows the JSON evidence faster than the BSON page.
        let title = "\n".repeat(extra / 2) + &"x".repeat(extra % 2);
        fixture.replace(sequence, padding(title)).await;
        let (json, _) = sizes(&fixture).await;
        assert_eq!(json, budget);

        let owner = &fixture.agent.owner;
        let (status, value) = fixture.request(owner.clone()).await;
        if budget <= LIMIT {
            fixture.assert_one_reference(status, &value);
        } else {
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(value["code"], "answer_preparation_required");
            assert!(value.get("items").is_none());
        }
        fixture.prepare().await;
        let (status, list) = fixture.request(owner.clone()).await;
        fixture.assert_one_reference(status, &list);
        let delivery = list["items"][0]["id"].as_str().unwrap();
        let download = fixture
            .get(owner.clone(), &format!("/{delivery}/download"))
            .await;
        assert_eq!(download.status(), StatusCode::OK);
        assert_eq!(to_bytes(download.into_body(), 3).await.unwrap(), "abc");
        fixture.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn mongo_range_and_preparation_apply_the_exact_bson_page_limit() {
    for budget in [LIMIT - 1, LIMIT, LIMIT + 1] {
        let fixture = Fixture::new(5, 1, 0).await;
        let sequence = START + 2;
        fixture.replace(sequence, padding(String::new())).await;
        let (_, base) = sizes(&fixture).await;
        fixture
            .replace(sequence, padding("x".repeat(budget - base)))
            .await;
        assert_eq!(sizes(&fixture).await.1, budget);

        let rows = fixture
            .store
            .agent_log_answer_range(
                &fixture.agent,
                START - 1,
                (fixture.answer - START) as u16,
                LIMIT,
            )
            .await
            .unwrap();
        assert_eq!(rows.is_some(), budget <= LIMIT);

        assert_eq!(fixture.advance().await.unwrap(), "preparing");
        let proof = fixture
            .client
            .database(&fixture.name)
            .collection::<Document>(legacy_answer::COLLECTION)
            .find_one(doc! {})
            .await
            .unwrap()
            .unwrap();
        let phase = proof.get_document("phase").unwrap();
        if budget <= LIMIT {
            assert_eq!(phase.get_str("state").unwrap(), "suffix");
        } else {
            assert_eq!(phase.get_str("state").unwrap(), "prefix");
            assert_eq!(phase.get_i64("before").unwrap(), START as i64 + 1);
        }
        fixture.prepare().await;
        let (status, list) = fixture.request(fixture.agent.owner.clone()).await;
        fixture.assert_one_reference(status, &list);
        fixture.cleanup().await;
    }
}
