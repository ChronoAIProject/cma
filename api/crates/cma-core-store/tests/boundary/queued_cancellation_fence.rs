use cma_core_store::{
    queued_cancellation_fence::{resources, Rows, WriteError},
    targeted_control_fence::rules::ResourceFence,
};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::bson::doc;

#[tokio::test]
async fn prepared_agent_update_is_applied_before_sandbox_fence() {
    for (prepared, agent_matches, expected_count) in
        [(true, true, 2), (false, true, 2), (true, false, 1)]
    {
        let mut writes = Vec::new();
        let prepared_doc = doc! {"$set": {"status": "cancelled"}};
        let result = resources(
            &mut writes,
            Rows {
                agent: "agt_fixture",
                agent_revision: 9,
                agent_created_at: "first",
                sandbox: "sbx_fixture",
                sandbox_revision: 11,
                sandbox_created_at: "second",
                schema_version: 7,
            },
            prepared.then(|| prepared_doc.clone()),
            |writes, resource, filter, update| async move {
                writes.push((resource, filter, update));
                let matched = u64::from(resource != ResourceFence::Agent || agent_matches);
                Ok::<_, ()>((writes, matched))
            },
        )
        .await;
        let fence = doc! {"$inc": {"agent_command_admission_fence": 1_i64}};
        assert_eq!(writes.len(), expected_count);
        assert_eq!(writes[0].0, ResourceFence::Agent);
        assert_eq!(
            writes[0].1.to_vec().unwrap(),
            doc! {
                "_id": "agt_fixture", "document_schema_version": {"$in": [1_i64, 2_i64]},
                "revision": 9_i64, "record.created_at": "first",
            }
            .to_vec()
            .unwrap()
        );
        assert_eq!(
            writes[0].2,
            if prepared {
                prepared_doc
            } else {
                fence.clone()
            }
        );
        if agent_matches {
            assert!(result.is_ok());
            assert_eq!(
                writes[1],
                (
                    ResourceFence::Sandbox,
                    doc! {
                        "_id":"sbx_fixture", "document_schema_version": 7_i64,
                        "revision": 11_i64, "record.created_at": "second",
                    },
                    fence
                )
            );
        } else {
            assert!(matches!(
                result,
                Err(WriteError::Ledger(CommandLedgerError::Conflict))
            ));
        }
    }
}
