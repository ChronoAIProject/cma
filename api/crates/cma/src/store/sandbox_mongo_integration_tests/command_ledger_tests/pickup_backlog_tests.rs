use cma_conversation_service::agent_command_worker::{AgentCommandExecution, AgentCommandWorker};
use cma_conversation_domain::command_attempt::CommandAttempt;
use cma_conversation_domain::command_preparation_error::CommandPreparationError;
use cma_conversation_domain::command_readiness::CommandReadiness;
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use futures_util::{stream, StreamExt};
use layer2_core::{RuntimeCapabilities, RuntimeCapability};
use std::time::Duration;
use std::{collections::BTreeSet, time::Instant};
use tokio::sync::{mpsc, oneshot, watch};

struct Claimed(mpsc::UnboundedSender<(AgentCommandId, oneshot::Sender<()>)>);

#[async_trait::async_trait]
impl AgentCommandExecution for Claimed {
    async fn check_queued(&self, _: &AdmittedAgentCommand) -> CommandReadiness {
        CommandReadiness::Ready
    }

    async fn prepare_queued(
        &self,
        _: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        panic!("claimed fixture work is ready")
    }

    async fn execute(&self, command: &AdmittedAgentCommand) -> CommandAttempt {
        assert!(command.work.lease.is_some());
        let (release, held) = oneshot::channel();
        self.0
            .send((command.receipt.envelope.command_id.clone(), release))
            .unwrap();
        held.await.unwrap();
        CommandAttempt::Reject(CommandFailureCode::AgentUnavailable)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mixed_backlog_shares_released_slots_and_settles_one_hundred_commands() {
    burst(50).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn all_interrupt_backlog_uses_all_slots_and_settles_one_hundred_commands() {
    burst(0).await;
}

async fn burst(ordinary: usize) {
    let (client, name) = database("control_burst").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let store_ref = &*store;
    let ids: BTreeSet<_> = stream::iter(0..100)
        .map(|i| async move {
            let mut parent = active_sandbox(&format!("sbx_burst_{i:03}"));
            parent.owner = SubjectId(format!("burst-owner-{i:03}"));
            store_ref.create_sandbox(parent.clone()).await.unwrap();
            let mut agent = ready_agent(&parent, &format!("agt_burst_{i:03}"));
            let mut req = work_tests::live_request(&agent, &parent, "burst");
            if i >= ordinary {
                agent.status = AgentStatus::Working;
                agent.conversation.active_turn = Some(1);
                agent.capabilities = RuntimeCapabilities::new([
                    RuntimeCapability::Conversation,
                    RuntimeCapability::Interrupt,
                ]);
                req.envelope.command = AgentCommand::Interrupt;
                req.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
                req.response_id = None;
            }
            insert_agent(store_ref, &agent, NOW).await;
            req.envelope.command_id = AgentCommandId(format!("cmd_{i:032}"));
            record(store_ref.reserve_command(req).await.unwrap())
                .receipt
                .envelope
                .command_id
        })
        .buffer_unordered(8)
        .collect()
        .await;
    assert_eq!(ids.len(), 100);
    store
        .agent_commands
        .create_index(crate::store::agent_commands::pending_interrupt_index())
        .await
        .unwrap();
    let (entered, mut claims) = mpsc::unbounded_channel();
    let worker =
        AgentCommandWorker::new(store.clone(), Arc::new(Claimed(entered)), "burst".into()).unwrap();
    let (shutdown, signal) = watch::channel(false);
    let started = Instant::now();
    let scheduler = crate::commands::CommandScheduler::new(worker)
        .with_control_pickup(store.clone(), None)
        .spawn(signal);
    let mut seen = BTreeSet::new();
    let mut initial = Vec::new();
    let mut next = Vec::new();
    let mut first_wave = 0;
    let mut refill_controls = 0;
    let first_stop = AgentCommandId(format!("cmd_{ordinary:032}"));
    tokio::time::timeout(Duration::from_secs(30), async {
        for _ in 0..8 {
            let (id, release) = claims.recv().await.unwrap();
            first_wave += usize::from(id >= first_stop);
            assert!(seen.insert(id.clone()));
            initial.push((id, release));
        }
        let mut released = 0;
        for (id, permit) in initial {
            if released < 3 && (ordinary == 0 || id < first_stop) {
                permit.send(()).unwrap();
                released += 1;
            } else {
                next.push(permit);
            }
        }
        assert_eq!(released, 3);
        for _ in 0..3 {
            let (id, permit) = claims.recv().await.unwrap();
            refill_controls += usize::from(id >= first_stop);
            assert!(seen.insert(id));
            next.push(permit);
        }
        for permit in next {
            permit.send(()).unwrap();
        }
        while seen.len() < 100 {
            let (id, permit) = claims.recv().await.unwrap();
            assert!(seen.insert(id));
            permit.send(()).unwrap();
        }
    })
    .await
    .expect("bounded scheduler filled and drained all 100 independent lanes");
    let terminal = doc! {"status":"failed", "record.work.failure.code":"agent_unavailable"};
    let settled = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if store
                .agent_commands
                .count_documents(terminal.clone())
                .await
                .unwrap()
                == 100
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
    assert_eq!(seen, ids);
    if settled.is_err() {
        let counts:Vec<_> = store.agent_commands.aggregate([doc!{"$group":{"_id":{"status":"$status","code":"$record.work.failure.code"},"n":{"$sum":1}}}]).await.unwrap().try_collect().await.unwrap();
        panic!("unsettled commands after all 100 claims: {counts:?}");
    }
    eprintln!("ordinary={ordinary} first_wave_controls={first_wave} next_three_controls={refill_controls} unique_claims=100 durable_refusals=100 elapsed_ms={}", started.elapsed().as_millis());
    client.database(&name).drop().await.unwrap();
    if ordinary == 0 {
        assert_eq!(first_wave, 8);
    }
    assert_eq!(refill_controls, 3);
}
