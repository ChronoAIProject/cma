use super::*;
use crate::{
    billing_golden,
    producer_token::{
        oauth::{
            tests::{issued, Server},
            ClientCredentialsProvider,
        },
        ProducerScope,
    },
    sandbox_usage_export::verify_v2_receiver_for_test,
};
use mongodb::{bson::DateTime, Client};

fn proof_bytes(build_sha: &str, observed_at_ms: i64, replicas: &[String]) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema_version": 1, "build_sha": build_sha,
        "observed_at_ms": observed_at_ms, "replicas": replicas,
    }))
    .unwrap()
}

#[test]
fn reader_proof_is_bound_to_the_release_and_bounded() {
    let release = "a".repeat(40);
    let members = ["one".into()];
    let valid = proof_bytes(&release, 10, &members);
    let proof = parse_proof(valid.as_slice(), Some(&release)).unwrap();
    assert_eq!(proof.digest, format!("{:x}", Sha256::digest(&valid)));
    assert_eq!(proof.fleet.replicas, BTreeSet::from(members));

    let mut wrong_schema: Value = serde_json::from_slice(&valid).unwrap();
    wrong_schema["schema_version"] = 2.into();
    let too_many: Vec<_> = (0..=MAX_MEMBERS).map(|n| format!("member-{n}")).collect();
    for invalid in [
        serde_json::to_vec(&wrong_schema).unwrap(),
        proof_bytes(&"b".repeat(40), 10, &["one".into()]),
        proof_bytes(&release, 10, &[]),
        proof_bytes(&release, 10, &too_many),
        b"{".to_vec(),
    ] {
        assert!(parse_proof(invalid.as_slice(), Some(&release)).is_err());
    }
    assert!(parse_proof(valid.as_slice(), None).is_err());
}

#[test]
fn reader_proof_enforces_the_byte_limit_even_for_valid_json() {
    let release = "a".repeat(40);
    let mut proof = proof_bytes(&release, 10, &["one".into()]);
    proof.resize(MAX_PROOF_BYTES as usize, b' ');
    assert!(parse_proof(proof.as_slice(), Some(&release)).is_ok());
    proof.push(b' ');
    assert!(serde_json::from_slice::<Fleet>(&proof).is_ok());
    assert_eq!(
        parse_proof(proof.as_slice(), Some(&release)).err(),
        Some("reader qualification too large"),
    );
}

#[tokio::test]
async fn allocated_writer_plan_defaults_to_version_one() {
    let plan = command(&["--migration-plan".into(), ID.into()])
        .await
        .unwrap();
    assert_eq!(plan["allocated_writer_version"], 1);
    assert_eq!(plan["minimum_reader"], 1);
    assert_eq!(plan["writes"], false);
    assert_eq!(plan["activation"], false);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn allocated_writer_requires_receiver_and_complete_fresh_fleet() {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let db = client.database(&format!("cma_allocated_{}", uuid::Uuid::new_v4().simple()));
    let build_sha = "a".repeat(40);
    let destination = "b".repeat(64);
    let observed_at_ms = db
        .run_command(doc! {"hello":1})
        .await
        .unwrap()
        .get_datetime("localTime")
        .unwrap()
        .timestamp_millis();
    let proof = proof_bytes(&build_sha, observed_at_ms, &["one".into(), "two".into()]);
    let proof = parse_proof(proof.as_slice(), Some(&build_sha)).unwrap();
    assert_eq!(read_compatible(&db).await.unwrap(), Writer::Legacy);
    assert_eq!(
        promote(&db, &Writer::Legacy, &proof, &destination, async {
            panic!("an unprepared writer must not contact the receiver")
        })
        .await,
        Err("allocated writer preparation is required")
    );
    assert_eq!(read_compatible(&db).await.unwrap(), Writer::Legacy);
    mutate(&db, None).await.unwrap();
    assert_eq!(read_compatible(&db).await.unwrap(), Writer::Prepared);
    let members = db.collection::<Document>(MEMBERS);
    members
        .insert_many(["one", "two"].map(|id| {
            doc! {
                "_id": id,
                "allocated_usage_reader": 2_i64,
                "allocated_usage_reader_build": &build_sha,
                "expires_at": DateTime::from_millis(observed_at_ms + 120_000),
            }
        }))
        .await
        .unwrap();
    let capabilities = String::from_utf8(billing_golden::bytes("c0-capabilities.json")).unwrap();

    async fn request(status: u16, response: String) -> Result<()> {
        let server = Server::new(vec![issued("fixture", 3600), (status, response)]).await;
        let provider = ClientCredentialsProvider::new(
            &server.url,
            "cma-fixture".into(),
            uuid::Uuid::new_v4().to_string(),
            ProducerScope::Usage,
        )
        .unwrap();
        let result = verify_v2_receiver_for_test(server.url.clone(), provider).await;
        let calls = server.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].0, "/api/v1/billing/sandboxes/usage-events");
        assert!(calls[1].1.contains_key("authorization"));
        assert!(calls[1].2.is_empty());
        result.map_err(|_| "fixture receiver unavailable")
    }

    assert_eq!(
        promote(&db, &Writer::Prepared, &proof, &destination, async {
            request(403, String::new()).await.map_err(str::to_owned)
        })
        .await,
        Err("allocated writer requires authenticated C0 support")
    );
    assert_eq!(read_compatible(&db).await.unwrap(), Writer::Prepared);

    members
        .update_one(
            doc! {"_id":"two"},
            doc! {"$set":{"allocated_usage_reader":1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(
        promote(&db, &Writer::Prepared, &proof, &destination, async {
            request(200, capabilities.clone())
                .await
                .map_err(str::to_owned)
        })
        .await,
        Err("allocated writer reader floor is unqualified")
    );
    assert_eq!(read_compatible(&db).await.unwrap(), Writer::Prepared);

    members
        .update_one(
            doc! {"_id":"two"},
            doc! {"$set":{"allocated_usage_reader":2_i64}},
        )
        .await
        .unwrap();
    let mut proof = proof;
    proof.fleet.observed_at_ms -= 61_000;
    assert_eq!(
        promote(&db, &Writer::Prepared, &proof, &destination, async {
            request(200, capabilities.clone())
                .await
                .map_err(str::to_owned)
        })
        .await,
        Err("allocated writer reader floor is unqualified")
    );
    assert_eq!(read_compatible(&db).await.unwrap(), Writer::Prepared);

    proof.fleet.observed_at_ms = observed_at_ms;
    proof.fleet.replicas.remove("two");
    assert_eq!(
        promote(&db, &Writer::Prepared, &proof, &destination, async {
            request(200, capabilities.clone())
                .await
                .map_err(str::to_owned)
        })
        .await,
        Err("allocated writer live replica inventory changed")
    );
    assert_eq!(read_compatible(&db).await.unwrap(), Writer::Prepared);

    proof.fleet.replicas.insert("two".into());
    members
        .update_one(doc! {"_id":"two"}, doc! {"$set":{"expires_at":"malformed"}})
        .await
        .unwrap();
    assert_eq!(
        promote(&db, &Writer::Prepared, &proof, &destination, async {
            request(200, capabilities.clone())
                .await
                .map_err(str::to_owned)
        })
        .await,
        Err("allocated writer reader floor is unqualified")
    );
    assert_eq!(read_compatible(&db).await.unwrap(), Writer::Prepared);
    members
        .update_one(
            doc! {"_id":"two"},
            doc! {"$set":{
                "expires_at":DateTime::from_millis(observed_at_ms + 120_000)
            }},
        )
        .await
        .unwrap();
    assert!(
        promote(&db, &Writer::Prepared, &proof, &destination, async {
            request(200, capabilities).await.map_err(str::to_owned)
        })
        .await
        .unwrap()
    );
    let promoted = read_compatible(&db).await.unwrap();
    assert_eq!(
        promoted,
        Writer::V2 {
            destination: destination.clone()
        }
    );
    assert!(!promote(&db, &promoted, &proof, &destination, async {
        panic!("an already completed promotion must not contact the receiver")
    })
    .await
    .unwrap());
    assert_eq!(
        promote(&db, &promoted, &proof, &"d".repeat(64), async {
            panic!("destination drift must not contact the receiver")
        })
        .await,
        Err("allocated writer destination changed")
    );
    assert_eq!(read_compatible(&db).await.unwrap(), promoted);
    db.drop().await.unwrap();
}
