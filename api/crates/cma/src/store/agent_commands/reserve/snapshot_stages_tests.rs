use super::*;
use crate::store::{agent_log::agent_log_indexes, agent_log_segments::mongo_tests::fixtures};
use futures_util::TryStreamExt;
use mongodb::bson::doc;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn reservation_witnesses_seek_to_the_log_head() {
    let (client, name) = fixtures::database("reserve_head").await;
    let db = client.database(&name);
    let log = db.collection::<Document>(AGENT_LOG);
    log.create_indexes(agent_log_indexes()).await.unwrap();
    let heads = db.collection::<Document>("heads");
    let depth = 512_i64;
    log.insert_many((1..=depth).map(|seq| doc! {"agent_id": "agent", "seq": seq}))
        .await
        .unwrap();

    log.insert_one(doc! {"agent_id": "malformed", "seq": mongodb::bson::Bson::MaxKey})
        .await
        .unwrap();

    for (agent_id, head, overflow, tail) in [
        (
            "agent",
            doc! {"last_seq": depth, "active_count": 1},
            false,
            Some(depth),
        ),
        (
            "agent",
            doc! {"last_seq": depth - 1, "active_count": 1},
            true,
            Some(depth - 1),
        ),
        (
            "agent",
            doc! {"last_seq": depth + 1, "active_count": 1},
            false,
            None,
        ),
        ("agent", doc! {"last_seq": 1, "active_count": 0}, true, None),
        (
            "agent",
            doc! {"last_seq": "bad", "active_count": 1},
            false,
            None,
        ),
        ("agent", doc! {}, false, None),
        (
            "malformed",
            doc! {"last_seq": 1, "active_count": 1},
            true,
            None,
        ),
        (
            "malformed",
            doc! {"last_seq": "bad", "active_count": 1},
            false,
            None,
        ),
    ] {
        let id = heads
            .insert_one(doc! {"log_head": head})
            .await
            .unwrap()
            .inserted_id;
        let mut pipeline = vec![doc! {"$match": {"_id": id}}];
        lookup_segmented_evidence(&mut pipeline, true, agent_id);
        let row = heads
            .aggregate(pipeline.clone())
            .await
            .unwrap()
            .try_next()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            !row.get_document("log_outside_high").unwrap().is_empty(),
            overflow
        );
        let witness = row.get_document("log_tail_witness").unwrap();
        match tail {
            Some(seq) => assert_eq!(witness.get_i64("seq").unwrap(), seq),
            None => assert!(witness.is_empty(), "unexpected tail witness {witness:?}"),
        }
        let plan = db
            .run_command(doc! {
                "explain": {"aggregate": heads.name(), "pipeline": pipeline, "cursor": {}},
                "verbosity": "executionStats",
            })
            .await
            .unwrap();
        let stages = plan.get_array("stages").unwrap();
        for field in ["log_outside_high", "log_tail_witness"] {
            let stage = stages
                .iter()
                .filter_map(|value| value.as_document())
                .find(|stage| {
                    stage
                        .get_document("$lookup")
                        .ok()
                        .and_then(|lookup| lookup.get_str("as").ok())
                        == Some(field)
                })
                .unwrap();
            for metric in ["totalKeysExamined", "totalDocsExamined"] {
                let count = stage
                    .get_i64(metric)
                    .or_else(|_| stage.get_i32(metric).map(i64::from))
                    .unwrap();
                assert!(
                    count <= 1,
                    "{field} {metric} examined {count} for one witness"
                );
            }
        }
    }
    db.drop().await.unwrap();
}
