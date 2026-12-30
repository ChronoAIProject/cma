//! Hold the actual preflight snapshot open while a second transaction renews.
use super::*;
use crate::store::agent_ownership::{MongoAgentOwnership, MEMBERS, OWNERS};
use layer2_core::agent_ownership::{
    Authority, Member, OwnershipCoordinator, OwnershipStore, RenewalBatch, PROTOCOL_VERSION,
};
use mongodb::{
    error::ErrorKind,
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Default)]
struct Commands {
    member_reads: usize,
    owner_reads: usize,
    owner_writes: usize,
    conflicts: usize,
}

async fn owned(
    suffix: &str,
) -> (
    MongoSandboxStore,
    Agent,
    Arc<Authority>,
    Arc<Mutex<Commands>>,
) {
    let (setup, name, _, agent) = legacy(suffix).await;
    gate(&setup, &name, &agent, true, true).await;
    MongoAgentOwnership::prepare_schema(&setup.database(&name))
        .await
        .unwrap();
    let commands = Arc::new(Mutex::new(Commands::default()));
    let seen = commands.clone();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let mut seen = seen.lock().unwrap();
        match event {
            CommandEvent::Started(event) => {
                match event.command.get_str("find") {
                    Ok(MEMBERS) => seen.member_reads += 1,
                    Ok(OWNERS) => seen.owner_reads += 1,
                    _ => (),
                }
                if event.command.get_str("update").ok() == Some(OWNERS) {
                    seen.owner_writes += 1;
                }
            }
            CommandEvent::Failed(event)
                if matches!(event.failure.kind.as_ref(),
                ErrorKind::Command(error) if error.code == 112) =>
            {
                seen.conflicts += 1
            }
            _ => (),
        }
    }));
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name)
        .await
        .unwrap()
        .enable_agent_ownership_with_admission("writer".into(), true)
        .await
        .unwrap()
        .with_segment_adoption_enabled(true);
    let coordinator = OwnershipCoordinator::register(
        store.agent_ownership.clone().unwrap(),
        Member {
            instance_id: "writer".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://writer.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 10,
        },
    )
    .await
    .unwrap();
    let placement = store.fixture_agent_placement(&agent).await;
    let authority = coordinator
        .acquire_target(&placement)
        .await
        .unwrap()
        .unwrap();
    *commands.lock().unwrap() = Commands::default();
    (store, agent, authority, commands)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn adoption_preflight_allows_owner_renewal_without_write_conflict() {
    renew_during_preflight(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restoring_the_preflight_owner_write_conflicts_with_renewal() {
    renew_during_preflight(true).await;
}

async fn renew_during_preflight(restore_write: bool) {
    let (store, agent, owner, commands) = owned("preflight_renewal").await;
    let mutation = output(&agent, "retained");
    let mut session = store.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    assert!(owner
        .run(scoped::adoption::selected(
            &store, &mutation, None, &mut scope
        ))
        .await
        .unwrap()
        .unwrap()
        .is_some());
    let session = scope.release();
    if restore_write {
        // Negative control. Reintroduce just the discarded publication fence
        // in this same snapshot before the independent renewal starts.
        assert!(owner
            .run(store.fence_agent_effect_transaction(&agent.id, session))
            .await
            .unwrap()
            .is_ok());
    }
    let preflight = std::mem::take(&mut *commands.lock().unwrap());
    let ownership = store.agent_ownership.as_ref().unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        ownership.renew_batch(std::slice::from_ref(&owner.token)),
    )
    .await;
    session.abort_transaction().await.unwrap();
    store
        .client
        .database(&store.agents.namespace().db)
        .drop()
        .await
        .unwrap();
    let renewal = commands.lock().unwrap();
    if restore_write {
        assert_eq!(preflight.owner_writes, 1);
        assert!(
            renewal.conflicts > 0,
            "the held fence must cause MongoDB code 112"
        );
        assert!(
            result.is_err(),
            "renewal committed through an open write fence"
        );
        return;
    }
    assert_eq!(
        renewal.conflicts, 0,
        "renewal hit MongoDB code 112 during preflight"
    );
    assert_eq!(preflight.owner_writes, 0);
    assert!(preflight.member_reads > 0 && preflight.owner_reads > 0);
    assert_eq!(renewal.owner_writes, 1);
    assert!(
        matches!(result, Ok(Ok(RenewalBatch::Committed(leases))) if leases.len() == 1 && leases[0].token == owner.token)
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn adoption_preflight_requires_authority_and_publication_fences_takeover() {
    let (store, agent, owner, commands) = owned("preflight_takeover").await;
    let mutation = output(&agent, "retained");
    assert!(matches!(
        scoped::adoption::prepare(&store, &mutation, None).await,
        Err(SandboxStoreError::Conflict)
    ));
    let prepared = owner
        .run(scoped::adoption::prepare(&store, &mutation, None))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ownership = store.agent_ownership.as_ref().unwrap();
    let target = store.fixture_agent_placement(&agent).await;
    ownership.release(&owner.token).await.unwrap();
    let successor = ownership
        .acquire_target(&target, &owner.token.instance_id)
        .await
        .unwrap()
        .unwrap();
    assert!(successor.token.epoch > owner.token.epoch);
    assert!(matches!(
        owner
            .run(scoped::adoption::prepare(&store, &mutation, None))
            .await
            .unwrap(),
        Err(SandboxStoreError::Conflict)
    ));
    let mut session = store.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    *commands.lock().unwrap() = Commands::default();
    let result = owner
        .run(scoped::apply(
            scoped::PublicationSource::Conversation,
            &store,
            &mutation,
            None,
            None,
            Some(&prepared),
            &mut scope,
        ))
        .await
        .unwrap();
    scope.release().abort_transaction().await.unwrap();
    assert!(matches!(
        result,
        Err(conversation::ApplyError::Domain(
            SandboxStoreError::Conflict
        ))
    ));
    assert_eq!(
        commands.lock().unwrap().owner_writes,
        1,
        "publication must write the owner fence"
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    store
        .client
        .database(&store.agents.namespace().db)
        .drop()
        .await
        .unwrap();
}
