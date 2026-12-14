use super::*;
use crate::store::agent_ownership::admission::MemberAdmission;
use crate::store::transaction_terminal::{
    with_member_permit, AdmittedTransaction, GuardedTerminal,
};
use futures_util::future::join_all;
use layer2_core::agent_ownership::{
    Authority, MaintenancePolicy, MaintenanceStep, OwnershipCoordinator, STORE_DEADLINE_MS,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

#[path = "mongo_member_delay_tests.rs"]
mod delay;

struct Manager {
    store: Arc<MongoAgentOwnership>,
    coordinator: Arc<OwnershipCoordinator>,
    agents: Vec<Arc<Authority>>,
}

async fn managers(agents_per_holder: usize) -> Vec<Manager> {
    let schema = fixture().await;
    let options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let mut managers = Vec::new();
    for index in 0..4 {
        let id = format!("holder-{index}");
        let client = Client::with_options(options.clone()).unwrap();
        let mut store =
            MongoAgentOwnership::open_existing(&client, schema.database.name()).unwrap();
        let mut heartbeat_options = options.clone();
        heartbeat_options.app_name = Some(format!("{}-{id}", schema.database.name()));
        store.heartbeat_client =
            Some(MongoAgentOwnership::heartbeat_client(heartbeat_options).unwrap());
        store.admission = Some(Arc::new(MemberAdmission::new(id.clone())));
        let store = Arc::new(store);
        let coordinator = OwnershipCoordinator::prepare_with_policy_options(
            store.clone(),
            member(&id),
            false,
            MaintenancePolicy::ContainFailures,
            true,
        );
        coordinator.activate().await.unwrap();
        managers.push(Manager {
            store,
            coordinator,
            agents: Vec::new(),
        });
    }
    let membership = schema.membership().await.unwrap();
    for manager in &mut managers {
        let id = &manager.coordinator.instance_id;
        let parent = parent_assigned_to(id, &membership);
        for i in 0..agents_per_holder {
            let agent = AgentId(format!("{id}-agent-{i}"));
            seed_agent(&schema, &agent, &parent).await;
            manager
                .agents
                .push(manager.coordinator.acquire(&agent).await.unwrap().unwrap());
        }
    }
    managers
}

impl Manager {
    async fn confirm_maintenance(&self) -> Instant {
        loop {
            match self.coordinator.maintain_step().await.unwrap() {
                MaintenanceStep::Confirmed { next_at, .. } => return next_at,
                MaintenanceStep::RetryAt(next_at) => tokio::time::sleep_until(next_at).await,
                MaintenanceStep::Draining => panic!("unexpected drain during maintenance"),
            }
        }
    }

    async fn sample(&self) -> Membership {
        let until = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        self.store
            .heartbeat_until(&self.coordinator.instance_id, until)
            .await
            .unwrap()
    }

    // A fenced effect writes the exact holder and Agent rows in one admitted
    // transaction. Optionally interleave a real confirmed heartbeat after taking
    // the transaction snapshot and before its first write.
    async fn effect(&self, token: &OwnershipToken, heartbeat: Option<&Manager>) -> bool {
        let permit = self
            .store
            .admit_member_write(
                &token.instance_id,
                Instant::now() + Duration::from_millis(STORE_DEADLINE_MS),
                "agent_effect",
            )
            .await
            .unwrap()
            .unwrap();
        let mut session = self.store.client.start_session().await.unwrap();
        let admitted = AdmittedTransaction::new(permit, &session);
        with_member_permit(Some(admitted), async {
            start_transaction(&mut session).await.unwrap();
            self.store
                .open_with_read(&token.instance_id, &mut session)
                .await
                .unwrap();
            if let Some(writer) = heartbeat {
                writer.sample().await;
            }
            match self
                .store
                .fence_transaction_writes(std::slice::from_ref(token), &mut session)
                .await
            {
                Ok(()) => {
                    assert!(matches!(
                        commit_transaction(&mut session).await,
                        CommitOutcome::Committed
                    ));
                    true
                }
                Err(FenceError::Driver(error))
                    if crate::store::driver_code(&error) == Some(112) =>
                {
                    // Mongo already aborted the transaction. Close the driver's
                    // transaction state before releasing this member permit.
                    let _ = session.abort_guarded().await;
                    false
                }
                Err(error) => panic!("unexpected effect fence failure: {:?}", error.into_store()),
            }
        })
        .await
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_confirmed_heartbeat_preserves_exact_effects_across_member_snapshots() {
    let managers = managers(1).await;
    let holder = &managers[0];
    let token = &holder.agents[0].token;
    for writer in [&managers[1], holder] {
        let before = holder
            .store
            .owners
            .find_one(doc! {"_id": token.agent_id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let committed = holder.effect(token, Some(writer)).await;
        let same_holder = writer.coordinator.instance_id == token.instance_id;
        eprintln!("same_holder={same_holder} first_effect_committed={committed}");
        if !committed {
            assert!(
                same_holder,
                "another member's heartbeat must leave this snapshot writable"
            );
            assert!(
                holder.effect(token, None).await,
                "fresh exact fence after confirmed abort"
            );
        }
        let after = holder
            .store
            .owners
            .find_one(doc! {"_id": token.agent_id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(owner_from(&after).unwrap().token, *token);
        assert_eq!(
            after.get_i64("effect_revision").unwrap(),
            before.get_i64("effect_revision").unwrap_or(0) + 1
        );
    }
    holder.store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn four_members_confirm_maintenance_during_disjoint_fenced_effects_and_batch_renewals() {
    let managers = managers(6).await;
    for _ in 0..4 {
        join_all(managers.iter().map(|manager| async move {
            let tokens: Vec<_> = manager
                .agents
                .iter()
                .map(|owner| owner.token.clone())
                .collect();
            let started = Instant::now();
            let (next, batch, single, effects) = tokio::join!(
                manager.confirm_maintenance(),
                manager.store.renew_batch(&tokens),
                manager.store.renew(&tokens[0]),
                join_all(tokens.iter().map(|token| manager.effect(token, None))),
            );
            assert_eq!(single.unwrap().token, tokens[0]);
            let RenewalBatch::Committed(leases) = batch.unwrap() else {
                panic!("exact owner batch did not commit")
            };
            assert_eq!(
                leases.iter().map(|lease| &lease.token).collect::<Vec<_>>(),
                tokens.iter().collect::<Vec<_>>()
            );
            let conflicts = effects.iter().filter(|committed| !**committed).count();
            for (committed, token) in effects.into_iter().zip(&tokens) {
                if !committed {
                    assert!(manager.effect(token, None).await);
                }
            }
            assert!(manager.agents.iter().all(|owner| owner.is_current()));
            eprintln!(
                "member={} maintenance_and_writes_ms={} first_effect_conflicts={conflicts}",
                manager.coordinator.instance_id,
                started.elapsed().as_millis()
            );
            tokio::time::sleep_until(next).await;
        }))
        .await;
    }
    for manager in &managers {
        for owner in &manager.agents {
            let row = manager
                .store
                .owners
                .find_one(doc! {"_id":owner.token.agent_id.as_str()})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(owner_from(&row).unwrap().token, owner.token);
            assert_eq!(row.get_i64("effect_revision").unwrap(), 4);
        }
    }
    managers[0].store.database.drop().await.unwrap();
}
