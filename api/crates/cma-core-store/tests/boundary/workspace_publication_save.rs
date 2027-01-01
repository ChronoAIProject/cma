use cma_core_store::workspace_publication_save::rules::{save_retry_stage, SaveRetryFacts};

#[test]
fn save_retry_distinguishes_pin_save_and_unobserved_paths() {
    let facts = || SaveRetryFacts {
        retry_enabled: true,
        renews_ordinary_work: true,
        creates_workspace: true,
        has_prepare_recovery: false,
        current_status: "preparing",
        target_status: "preparing",
        current_is_initial: true,
        target_is_initial: true,
        current_execution: false,
        target_execution: true,
    };
    assert_eq!(save_retry_stage(facts()), Some("pre_effect_pin"));
    for data in [
        SaveRetryFacts {
            target_status: "ready",
            ..facts()
        },
        SaveRetryFacts {
            target_is_initial: false,
            ..facts()
        },
        SaveRetryFacts {
            current_execution: true,
            ..facts()
        },
        SaveRetryFacts {
            target_execution: false,
            ..facts()
        },
    ] {
        assert_eq!(save_retry_stage(data), Some("workspace_save"));
    }
    for data in [
        SaveRetryFacts {
            retry_enabled: false,
            ..facts()
        },
        SaveRetryFacts {
            renews_ordinary_work: false,
            ..facts()
        },
        SaveRetryFacts {
            creates_workspace: false,
            ..facts()
        },
        SaveRetryFacts {
            has_prepare_recovery: true,
            ..facts()
        },
    ] {
        assert_eq!(save_retry_stage(data), None);
    }
}

#[tokio::test]
async fn publication_reads_the_exact_workspace_at_majority() {
    use super::played_server::{self, page, refused, take};
    use cma_core_store::workspace_publication_save::observe_publication;
    use layer2_core::sandbox::{store::SandboxStoreError, Workspace};
    use mongodb::bson::{deserialize_from_document, doc, serialize_to_document, Document};

    let (client, server) = played_server::start().await;
    let rows = client
        .database(played_server::DATABASE)
        .collection("workspaces");
    let expected = super::workspace_removal_children::workspace();
    let mut other = expected.clone();
    other.revision += 1;
    let decode = |row: &Document| -> Result<Workspace, SandboxStoreError> {
        deserialize_from_document(row.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    };
    for (reply, matched) in [
        (page(vec![serialize_to_document(&expected).unwrap()]), true),
        (page(vec![serialize_to_document(&other).unwrap()]), false),
        (page(vec![doc! {"_id": expected.id.as_str()}]), false),
        (page(vec![]), false),
        (refused(), false),
    ] {
        server.lock().unwrap().find("workspaces", reply);
        assert_eq!(observe_publication(&rows, &expected, decode).await, matched);
        let commands = take(&server);
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].get_str("find").unwrap(), "workspaces");
        assert_eq!(
            commands[0].get_document("filter").unwrap(),
            &doc! {"_id": expected.id.as_str()}
        );
        assert_eq!(
            commands[0]
                .get_document("readConcern")
                .unwrap()
                .get_str("level")
                .unwrap(),
            "majority"
        );
    }
}
