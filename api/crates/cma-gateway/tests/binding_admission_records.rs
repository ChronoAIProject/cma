use cma_gateway::binding_store::{
    binding_driver_error, BindingFenceStore, BindingTransactionError, FenceError,
};
use layer2_core::{
    profiles::content_digest,
    sandbox::{
        command_test_support::{agent, sandbox, workspace, NOW},
        store::{
            AgentAdmission, SandboxAdmission, SandboxAdmissionName, SandboxStoreError,
            WorkspaceAdmission, WorkspaceAdmissionKind,
        },
        AgentStatus, SandboxStatus,
    },
    CoreError,
};
use mongodb::{
    bson::{doc, Document},
    error::{CommandError, Error, ErrorKind},
    Client,
};

#[tokio::test]
async fn unbound_admissions_skip_database_reads() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=20")
        .await
        .unwrap();
    let database = client.database("binding_admission_fixture");
    let bindings = database.collection("bindings");
    let conversations = database.collection("conversations");
    let store = BindingFenceStore::new(&bindings, &conversations, false, 1);
    let mut session = client.start_session().await.unwrap();
    let mut sandbox = sandbox("sbx_fixture", "owner");
    sandbox.name = "Admission fixture".into();
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.profile.digest = content_digest(&sandbox.profile.content).unwrap();
    let name = SandboxAdmissionName::Exact(sandbox.name.clone());
    let sandbox = SandboxAdmission::new(sandbox, name, 4, NOW.into()).unwrap();
    let workspace = WorkspaceAdmission {
        binding: None,
        workspace: workspace("ws_fixture", "sbx_fixture", "owner"),
        kind: WorkspaceAdmissionKind::Manual,
        event_at: NOW.into(),
    };
    let agent = agent(
        "agt_fixture",
        "wt_fixture",
        "ws_fixture",
        "sbx_fixture",
        "owner",
        AgentStatus::Ready,
    );
    let agent = AgentAdmission {
        binding: None,
        created_by: None,
        owner: agent.owner,
        workspace_id: agent.workspace_id,
        agent_id: agent.id,
        worktree_id: agent.worktree_id,
        profile: agent.profile,
        capabilities: agent.capabilities,
        title: None,
        first_message: None,
        origin: agent.origin,
        creation_key: agent.creation_key,
        event_at: NOW.into(),
    };
    assert!(matches!(
        store
            .admit_sandbox(&sandbox, &mut session, |_| panic!(
                "unexpected binding read"
            ))
            .await,
        Ok(None)
    ));
    assert!(store
        .admit_workspace(&workspace, &mut session, |_| panic!(
            "unexpected binding read"
        ))
        .await
        .is_ok());
    assert!(store
        .admit_agent(
            &agent,
            &mut session,
            |_| panic!("unexpected binding read"),
            |_| panic!("unexpected conversation read")
        )
        .await
        .is_ok());
}

#[test]
fn aborted_binding_preserves_opaque_errors() {
    let domain = CoreError::InvalidState("retained binding".into());
    assert_eq!(
        BindingTransactionError::from(domain.clone())
            .into_core(|_| panic!("unexpected driver conversion")),
        domain
    );
    let driver = BindingTransactionError::Driver(Error::custom(17_u64));
    assert_eq!(
        driver.into_core(|error| {
            assert_eq!(error.get_custom::<u64>(), Some(&17));
            CoreError::RuntimeUnavailable("binding driver failed".into())
        }),
        CoreError::RuntimeUnavailable("binding driver failed".into())
    );
    assert!(matches!(
        FenceError::from(SandboxStoreError::Conflict),
        FenceError::Domain(SandboxStoreError::Conflict)
    ));
    assert!(
        matches!(FenceError::from(Error::custom(19_u64)), FenceError::Driver(error) if error.get_custom::<u64>() == Some(&19))
    );

    // MongoDB documents server error 11000 as DuplicateKey.
    let command: CommandError = mongodb::bson::deserialize_from_document(
        doc! {"code":11000, "codeName":"DuplicateKey", "errmsg":"fixture duplicate"},
    )
    .unwrap();
    assert!(matches!(
        binding_driver_error(ErrorKind::Command(command).into()),
        SandboxStoreError::Conflict
    ));
    let error = Error::custom(Document::new());
    let expected = error.to_string();
    assert!(
        matches!(binding_driver_error(error), SandboxStoreError::Unavailable(reason) if reason == expected)
    );
}
