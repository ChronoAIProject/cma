use super::*;

pub(super) async fn seed_launch(
    store: &MongoSandboxStore,
    sandbox: Sandbox,
    workspace_pin: Option<&Document>,
) {
    // Replay the original Launch admission before numbered Create existed.
    let name = SandboxAdmissionName::Exact(sandbox.name.clone());
    let admission = SandboxAdmission::new(sandbox, name, 100, NOW.into()).unwrap();
    let mut parent = crate::store::sandboxes::admitted_sandbox_document(
        &admission.sandbox,
        1,
        &admission.name,
        &admission.admission_fingerprint,
    )
    .unwrap();
    if let Some(pin) = workspace_pin {
        parent.insert("op_create_workspace", pin.clone());
    }
    let event = SandboxEvent {
        sandbox_id: admission.sandbox.id.clone(),
        seq: 1,
        appended_at: NOW.into(),
        kind: SandboxEventKind::Created,
    };
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    store
        .sandboxes
        .insert_one(parent)
        .session(&mut session)
        .await
        .unwrap();
    store
        .sandbox_events
        .insert_one(event_document(&event).unwrap())
        .session(&mut session)
        .await
        .unwrap();
    crate::store::sandbox_usage::lifecycle_event(
        store,
        &mut session,
        &event,
        admission.sandbox.revision,
    )
    .await
    .map_err(|error| match error {
        crate::store::sandbox_events::TransactionEventError::Domain(error) => error,
        crate::store::sandbox_events::TransactionEventError::Driver(error) => {
            SandboxStoreError::Unavailable(error.to_string())
        }
    })
    .unwrap();
    session.commit_transaction().await.unwrap();
}
