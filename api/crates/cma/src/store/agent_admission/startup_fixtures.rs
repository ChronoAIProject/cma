//! Admissions that the startup tests share.
use super::*;

pub(super) async fn assert_startup_admission_custody(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
) {
    use layer2_core::sandbox::agent_io::{AgentCommandWorkerStore, CommandClaimRequest};
    let now = std::time::SystemTime::now();
    assert!(store
        .claim_next_command(CommandClaimRequest {
            agent_id: admission.agent_id.clone(),
            holder: "fixture-command-worker".into(),
            now: layer2_core::rfc3339_at(now),
            expires_at: layer2_core::rfc3339_at(now + std::time::Duration::from_secs(5)),
        })
        .await
        .unwrap()
        .is_none());
    assert_created_snapshot_reconciliation(store, admission).await;
}

async fn assert_created_snapshot_reconciliation(
    store: &MongoSandboxStore,
    initial: &AgentAdmission,
) {
    use crate::store::agent_log_segments::{
        publication, schema, transaction_scope::TransactionScope, writer_gate,
    };
    use layer2_core::sandbox::store::{AgentLogPublicationIdentity, AgentLogStore, AgentStore};
    let mut admission = initial.clone();
    admission.creation_key.push_str("-snapshot");
    admission.agent_id = layer2_core::AgentId::generate();
    admission.worktree_id = layer2_core::WorktreeId::generate();
    admission.first_message = None;
    let mut session = store.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let mut receipt =
        match Box::pin(apply_admission(store, &admission, false, None, &mut scope)).await {
            Ok(AdmissionReceipt::Created(receipt)) => receipt,
            _ => panic!("fresh snapshot fixture was not admitted"),
        };
    scope.release().commit_transaction().await.unwrap();
    let committed_at = session.operation_time().unwrap();
    for at in [None, Some(committed_at)] {
        assert!(reconcile_created(store, &receipt, at).await.unwrap());
    }
    let filter = doc! {"_id": admission.agent_id.as_str()};
    let database = store.client.database(&store.agents.namespace().db);
    schema::migrate(&database).await.unwrap();
    crate::store::migrations::agent_log_source_keys::prepare_for_test(&database).await;
    let mut gate = store.client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut gate)
        .await
        .unwrap();
    assert!(writer_gate::replace(
        &database,
        writer_gate::GateName::Segments,
        0,
        writer_gate::Policy {
            enabled: true,
            agents: vec![admission.agent_id.to_string()],
            ..Default::default()
        },
        &mut gate
    )
    .await
    .is_ok());
    gate.commit_transaction().await.unwrap();
    let kind = layer2_core::sandbox::AgentLogKind::ModeChanged {
        mode: "code".into(),
    };
    store
        .append_agent_log_keyed(
            &admission.agent_id,
            &AgentLogPublicationIdentity {
                key: "created-snapshot-adoption".into(),
                fingerprint: publication::request_digest(&kind)
                    .unwrap()
                    .bytes
                    .try_into()
                    .unwrap(),
                appended_at: admission.event_at.clone(),
            },
            kind,
        )
        .await
        .unwrap();
    // The segmented fixture uses the aggregate at the time its history was adopted.
    receipt.creation.agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let before = store
        .agents
        .find_one(filter.clone())
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert!(crate::store::agent_log_segments::read_format(&before)
        .unwrap()
        .is_some());
    for at in [None, session.operation_time()] {
        assert!(reconcile_created(store, &receipt, at).await.unwrap());
    }
    let event = &receipt.agent_event;
    let event_id = format!("{}:{:020}", event.sandbox_id, event.seq);
    let removed = store
        .sandbox_events
        .delete_one(doc! {"_id": event_id})
        .session(&mut session)
        .await
        .unwrap();
    assert_eq!(removed.deleted_count, 1);
    for at in [None, session.operation_time()] {
        assert!(!reconcile_created(store, &receipt, at).await.unwrap());
    }
    assert_eq!(store.agents.find_one(filter).await.unwrap(), Some(before));
}

pub(super) fn attach_startup_fixture_home(sandbox: &mut layer2_core::sandbox::Sandbox) {
    let mut home = layer2_core::sandbox::SandboxHome::reserve(
        &sandbox.id,
        layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 1,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(layer3_adapter::HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-home".into(),
        storage_generation: "fixture-volume-generation".into(),
    })
    .unwrap();
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox.validate().expect("valid startup parent fixture");
}
