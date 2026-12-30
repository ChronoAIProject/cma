use cma_core_store::reservation_snapshot_witnesses::{
    lookup_segmented_evidence, sandbox_projection_stage,
};
use mongodb::bson::{doc, Bson};

#[test]
fn lookup_stages_keep_the_retained_order_and_only_append_an_active_tail() {
    let initial = doc! {"$match": {"_id": "agent"}};
    let mut basic = vec![initial.clone()];
    lookup_segmented_evidence(&mut basic, false, "agent", "segments", "log");
    let mut active = vec![initial.clone()];
    lookup_segmented_evidence(&mut active, true, "agent", "segments", "log");

    assert_eq!(active[0], initial);
    assert_eq!(basic.len(), 11);
    assert_eq!(active.len(), 13);
    assert_eq!(&active[..basic.len()], &basic);
    for (pair, (name, collection)) in active[1..].chunks_exact(2).zip([
        ("log_unexpected_seal", "segments"),
        ("log_prev_seal", "segments"),
        ("log_creation", "log"),
        ("log_outside_low", "log"),
        ("log_outside_high", "log"),
        ("log_tail_witness", "log"),
    ]) {
        let lookup = pair[0].get_document("$lookup").unwrap();
        assert_eq!(lookup.get_str("as").unwrap(), name);
        assert_eq!(lookup.get_str("from").unwrap(), collection);
        let pipeline = lookup.get_array("pipeline").unwrap();
        let predicate = pipeline[0]
            .as_document()
            .unwrap()
            .get_document("$match")
            .unwrap();
        assert_eq!(predicate.get_str("agent_id").unwrap(), "agent");
        assert!(pipeline
            .iter()
            .any(|stage| stage.as_document().unwrap().get("$limit") == Some(&Bson::Int64(1))));
        assert_eq!(
            pair[1],
            doc! {"$set": { name: { "$ifNull": [ {"$arrayElemAt": [format!("${name}"), 0]}, {} ] } }}
        );
    }
    let high = active[9]
        .get_document("$lookup")
        .unwrap()
        .get_document("let")
        .unwrap();
    assert_eq!(
        high,
        &doc! {"last": {"$cond": [{"$in": [{"$type": "$log_head.last_seq"}, ["int", "long"]]}, "$log_head.last_seq", Bson::MaxKey]}}
    );
}

#[test]
fn sandbox_projection_leaves_the_full_profile_available() {
    assert_eq!(
        sandbox_projection_stage(),
        doc! {"$set": {
            "warm_pool_v2_claim_guard": "$$REMOVE",
            "op_terminal_result": "$$REMOVE",
            "op_image_update_result": "$$REMOVE",
            "op_image_update_target": "$$REMOVE",
            "op_image_update_rollback": "$$REMOVE",
            "op_image_update_target_dispatch": "$$REMOVE",
            "op_committed_phase": "$$REMOVE",
        }}
    );
}
