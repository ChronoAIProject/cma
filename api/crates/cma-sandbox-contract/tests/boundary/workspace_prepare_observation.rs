use cma_sandbox_contract::workspace_prepare_observation::{
    initialize_rpc, inspection, invalid_receipt, native_transport, observe, Code, Observation,
    Stage,
};

#[tokio::test]
async fn initialization_records_transport_only_inside_its_marker() {
    let (result, unrelated) = observe(async {
        native_transport();
        Err::<(), _>("unrelated")
    })
    .await;
    assert_eq!(result, Err("unrelated"));
    assert_eq!(unrelated, None);

    let (result, transport) = observe(initialize_rpc(async {
        native_transport();
        Err::<(), _>("initialize")
    }))
    .await;
    assert_eq!(result, Err("initialize"));
    assert_eq!(
        transport,
        Some(Observation {
            stage: Stage::PrepareRpc,
            code: Code::Transport,
            wire_retryable: None,
        }),
    );

    assert_eq!(initialize_rpc(async { 17 }).await, 17);
}

#[tokio::test]
async fn events_preserve_result_and_the_last_observation() {
    let ((child, value), parent) = observe(async {
        inspection();
        let (value, child) = observe(async {
            invalid_receipt();
            29
        })
        .await;
        (child, value)
    })
    .await;
    assert_eq!(value, 29);
    assert_eq!(
        child,
        Some(Observation {
            stage: Stage::ReceiptValidation,
            code: Code::InvalidReceipt,
            wire_retryable: None,
        }),
    );
    assert_eq!(
        parent,
        Some(Observation {
            stage: Stage::RuntimeInspection,
            code: Code::Local,
            wire_retryable: None,
        }),
    );
    let (_, last) = observe(async {
        inspection();
        invalid_receipt();
    })
    .await;
    assert_eq!(last, child);
}

#[test]
fn workspace_observation_keeps_stored_tags_and_rejects_extra_fields() {
    let json = r#"{"stage":"recovery_rpc","code":"workspace_recovery_attempt_failed","wire_retryable":true}"#;
    let observation: Observation = serde_json::from_str(json).unwrap();
    assert_eq!(
        observation,
        Observation {
            stage: Stage::RecoveryRpc,
            code: Code::WorkspaceRecoveryAttemptFailed,
            wire_retryable: Some(true),
        },
    );
    assert_eq!(serde_json::to_string(&observation).unwrap(), json);
    assert!(serde_json::from_str::<Observation>(
        r#"{"stage":"prepare_rpc","code":"transport","wire_retryable":null,"extra":0}"#,
    )
    .unwrap_err()
    .to_string()
    .contains("unknown field `extra`"));
}

#[test]
fn stored_workspace_diagnostic_preserves_fields_and_spelling() {
    let observed = Observation {
        stage: Stage::RecoveryRpc,
        code: Code::WorkspaceRecoveryPublicationPending,
        wire_retryable: Some(false),
    };
    let canonical = concat!(
        r#"{"stage":"recovery_rpc","code":"workspace_recovery_publication_pending","#,
        r#""wire_retryable":false}"#,
    );
    assert_eq!(serde_json::to_string(&observed).unwrap(), canonical);
    assert_eq!(serde_json::from_str::<Observation>(canonical).unwrap(), observed);
    assert_eq!(
        serde_json::to_string(&Observation { wire_retryable: None, ..observed }).unwrap(),
        canonical.replace("false", "null"),
    );
    let unknown = canonical.replace("false}", "false,\"unexpected\":0}");
    assert!(serde_json::from_str::<Observation>(&unknown).is_err());
}
