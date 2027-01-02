use cma_core_store::snapshot_batched_children::{
    children_pipeline,
    rules::{child_envelope, ChildEnvelope},
};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson};

#[test]
fn agent_projection_precedes_the_envelope_size_check() {
    for (tag, kind) in [
        ("workspace", ChildEnvelope::Workspace),
        ("worktree", ChildEnvelope::Worktree),
        ("agent", ChildEnvelope::Agent),
        ("oversized", ChildEnvelope::Oversized),
        ("oversized-agent", ChildEnvelope::Unknown),
        ("Agent", ChildEnvelope::Unknown),
    ] {
        assert_eq!(child_envelope(tag), kind);
    }

    let id = SandboxId("sbx_test".into());
    let projection = doc! {"_id": 1_i32};
    let projected = children_pipeline(&id, "worktrees", "agents", Some(projection.clone()));
    let complete = children_pipeline(&id, "worktrees", "agents", None);
    assert_eq!(projected.len(), 4);
    assert_eq!(projected[..3], complete[..3]);
    let agent_branch = |pipeline: &[mongodb::bson::Document]| {
        let union = pipeline[3].get_document("$unionWith").unwrap();
        assert_eq!(union.get_str("coll").ok(), Some("agents"));
        union.get_array("pipeline").unwrap().clone()
    };
    let stages = agent_branch(&projected);
    assert_eq!(
        stages,
        vec![
            Bson::Document(doc! { "$match": {"sandbox_id": "sbx_test"} }),
            Bson::Document(doc! { "$project": projection }),
            Bson::Document(doc! { "$replaceWith": { "$cond": [
                { "$gt": [{ "$bsonSize": "$$ROOT" }, 16_777_088_i32] },
                { "kind": { "$literal": "oversized" } },
                { "kind": { "$literal": "agent" }, "value": "$$ROOT" },
            ]}}),
        ]
    );
    assert_eq!(
        agent_branch(&complete),
        vec![stages[0].clone(), stages[2].clone()]
    );
}
