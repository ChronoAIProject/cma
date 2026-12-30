use cma_sandbox_contract::workspace_prepare_observation::{Code, Observation, Stage};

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
