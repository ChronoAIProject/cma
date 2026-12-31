use cma_core_store::segment_response_boundary::{
    read_boundary,
    rules::{plan, BoundaryScan},
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::doc;

#[tokio::test]
async fn boundary_plan_preserves_read_bounds_and_error_precedence() {
    let max = i64::MAX as u64;
    assert_eq!(plan(u64::MAX, u64::MAX), BoundaryScan::Exhausted);
    assert_eq!(
        plan(7, max),
        BoundaryScan::Read {
            turn: 7,
            through: i64::MAX
        }
    );
    // The existing lookup issues an empty query even for inverted bounds.
    assert_eq!(
        plan(9, 7),
        BoundaryScan::Read {
            turn: 9,
            through: 7
        }
    );
    let skip = read_boundary(plan(max + 1, max + 1), "agt_probe", |_| async {
        panic!("exhausted interval read the database");
    })
    .await
    .unwrap();
    assert_eq!(skip, None);
    for (turn, through, expected) in [
        (
            max + 1,
            max + 2,
            "response turn exceeds the BSON integer range",
        ),
        (
            7,
            max + 1,
            "response boundary exceeds the BSON integer range",
        ),
    ] {
        let result = read_boundary(plan(turn, through), "agt_probe", |_| async {
            panic!("invalid bound read the database");
        })
        .await;
        assert!(matches!(result, Err(SandboxStoreError::Corrupt(message)) if message == expected));
    }
}

#[tokio::test]
async fn returned_coordinate_must_be_strictly_after_turn_and_within_boundary() {
    let plan = plan(7, 9);
    let mut effects = Vec::new();
    let recorder = &mut effects;
    let final_row = read_boundary(plan, "agt_probe", |filter| async move {
        recorder.push(filter);
        Ok(Some(doc! {"seq": 9_i64}))
    })
    .await
    .unwrap();
    assert_eq!(final_row, Some(9));
    assert_eq!(
        effects,
        vec![doc! {
            "agent_id": "agt_probe", "seq": {"$gt": 7_i64, "$lte": 9_i64},
            "record.kind.type": "turn_started",
        }]
    );
    assert_eq!(
        read_boundary(plan, "agt_probe", |_| async { Ok(None) })
            .await
            .unwrap(),
        None
    );
    for row in [
        doc! {},
        doc! {"seq": 8_i32},
        doc! {"seq": -1_i64},
        doc! {"seq": 7_i64},
        doc! {"seq": 10_i64},
    ] {
        assert!(matches!(
            read_boundary(plan, "agt_probe", |_| async move { Ok(Some(row)) }).await,
            Err(SandboxStoreError::SequenceConflict)
        ));
    }
}
