use super::super::super::support::{open_manager, register_manager};
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication, RetirementReceipt,
};
use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
use crate::sandbox::worker_tests::lifecycle_queue_tests;
use crate::store::outbox_debts::{
    AttemptResult, ClaimOutcome, CredentialTarget, DebtPayload, HomeReleaseTarget, WriteDisposition,
};
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::MaintenancePolicy;
use layer2_core::sandbox::store::{AgentStore, SandboxStore};
use layer2_core::{
    sandbox_shard_id, AgentId, CompensationDebtKind, DeterministicKeyTree, OutboxStatus, SandboxId,
};
use mongodb::{bson::DateTime, Client};
use std::time::{Duration, SystemTime};
use std::{io::Write, os::unix::process::ExitStatusExt, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::Command,
    time::timeout,
};

const MONGO_URI: &str = "CHRONO_TEST_MONGODB_URI";
const CRASH_DATABASE: &str = "CMA_TEST_B5B_CRASH_DATABASE";
const CRASH_AGENT: &str = "CMA_TEST_B5B_CRASH_AGENT";
const CRASH_RELAY: &str = "CMA_TEST_B5B_CRASH_RELAY";
const CRASH_BEFORE_SEAL: &str = "CMA_TEST_B5B_CRASH_BEFORE_SEAL";
const CRASH_SANDBOX: &str = "sbx_b5b_process_loss";
const CRASH_MEMBER: &str = "fixture-retire-child";
const SURVIVOR: &str = "fixture-retire-survivor";
const CRASH_OPERATION: &str = "fixture-owner-delete";
const ORIGINAL_MINT: &str = "mint_00000000-0000-4000-8000-000000000031";
const BOUND: Duration = Duration::from_secs(25);
const RETENTION: Duration = Duration::from_secs(3_600);

fn mongo_uri() -> String {
    std::env::var(MONGO_URI)
        .expect("CHRONO_TEST_MONGODB_URI must point at a disposable replica set")
}

async fn seal_before_process_loss(name: String) {
    assert!(name
        .strip_prefix("cma_b5_routes_")
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()));
    let client = Client::with_uri_str(mongo_uri()).await.unwrap();
    let database = client.database(&name);
    let address = std::env::var(CRASH_RELAY).unwrap();
    let (store, manager) = open_manager(&database, CRASH_MEMBER, address).await;
    let agent = AgentId(std::env::var(CRASH_AGENT).unwrap());
    let _authority = manager.coordinator.acquire(&agent).await.unwrap().unwrap();
    let sandbox = store
        .get_sandbox(&SandboxId(CRASH_SANDBOX.into()))
        .await
        .unwrap()
        .unwrap();
    if std::env::var_os(CRASH_BEFORE_SEAL).is_some() {
        await_termination("retirement seal not started").await;
        return;
    }
    let request = RetireRequest {
        sandbox_id: &sandbox.id,
        owner: &sandbox.owner,
        op_id: CRASH_OPERATION,
        member: CRASH_MEMBER,
        now_ms: DateTime::now().timestamp_millis(),
    };
    assert!(matches!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Sealed(_)
    ));
    // Announce only after Mongo confirms the seal. The parent terminates
    // this Manager before it can deliver the receipt or start a debt worker.
    await_termination("retirement seal committed").await;
}

async fn await_termination(message: &str) {
    {
        let mut output = std::io::stdout().lock();
        writeln!(output, "\n{message}").unwrap();
        output.flush().unwrap();
    }
    std::future::pending::<()>().await;
}

pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn exercise_process_loss(
    test: &str,
) {
    exercise(test, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_capture_survives_manager_process_loss() {
    let test = concat!(
        module_path!(),
        "::retirement_capture_survives_manager_process_loss"
    );
    Box::pin(exercise(test, true)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn both_manager_drain_policies_join_capture_before_releasing_ownership() {
    let client = Client::with_uri_str(mongo_uri()).await.unwrap();
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        let database = client.database(&format!("b5b_drain_{}", uuid::Uuid::new_v4().simple()));
        let tasks = crate::agent_lifecycle::LifecycleDrain::fixture(1);
        let (_, manager) = register_manager(
            &database,
            "fixture-draining-member",
            "http://127.0.0.1:1".into(),
            policy,
            tasks.clone(),
        )
        .await;
        let child = AgentId("fixture-owned-agent".into());
        manager.coordinator.acquire(&child).await.unwrap().unwrap();
        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, wait) = tokio::sync::oneshot::channel();
        assert!(tasks.spawn_fixture(async move {
            // A started blocking call keeps its join even after cancellation.
            tokio::task::block_in_place(|| {
                entered.send(()).unwrap();
                wait.blocking_recv().unwrap();
            });
        }));
        timeout(Duration::from_secs(3), started)
            .await
            .unwrap()
            .unwrap();
        let draining = tokio::spawn({
            let manager = manager.clone();
            async move { manager.drain().await }
        });
        timeout(Duration::from_secs(3), async {
            while !tasks.is_closed() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(!manager.is_ready());
        assert!(!tasks.spawn_fixture(async {}));
        assert!(manager
            .coordinator
            .store
            .owner(&child)
            .await
            .unwrap()
            .is_some());
        assert!(!draining.is_finished());
        release.send(()).unwrap();
        timeout(Duration::from_secs(5), draining)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(manager
            .coordinator
            .store
            .owner(&child)
            .await
            .unwrap()
            .is_none());
        database.drop().await.unwrap();
    }
}

async fn exercise(test: &str, before_seal: bool) {
    if let Ok(name) = std::env::var(CRASH_DATABASE) {
        return seal_before_process_loss(name).await;
    }
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let seeded = store.seed_native_retirement_fixture(CRASH_SANDBOX).await;
    let sandbox = store
        .get_sandbox(&seeded.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let (_, channel) = store
        .seed_b5_owned_route(&database, &sandbox, "process-loss", "c")
        .await;
    store
        .seed_b5_retirement_issuance(&sandbox, ORIGINAL_MINT, &"a".repeat(64))
        .await;
    let mut agent = lifecycle_queue_tests::ready_agent(&sandbox, SystemTime::now());
    agent.conversation.runtime_generation = seeded.runtime.provision_generation;
    store.create_agent(agent.clone()).await.unwrap();
    store.seed_b5_command(&sandbox, &agent, false).await;
    let before = retirement_snapshot(&database, &sandbox).await;
    assert!(before.debts.is_empty());
    assert_eq!(before.hierarchy["agent_commands"].len(), 1);
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let relay = format!("http://{}", listener.local_addr().unwrap());
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            test.strip_prefix("cma::").unwrap_or(test),
            "--ignored",
            "--nocapture",
        ])
        .env_clear()
        .env(MONGO_URI, mongo_uri())
        .env(CRASH_DATABASE, database.name())
        .env(CRASH_AGENT, agent.id.as_str())
        .env(CRASH_RELAY, &relay)
        .env("RUST_MIN_STACK", "33554432")
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    let barrier = if before_seal {
        command.env(CRASH_BEFORE_SEAL, "1");
        "retirement seal not started"
    } else {
        "retirement seal committed"
    };
    let mut child = command.spawn().unwrap();
    assert_ne!(child.id().unwrap(), std::process::id());
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    timeout(BOUND, async {
        loop {
            let line = lines
                .next_line()
                .await
                .unwrap()
                .expect("Manager exited before confirming the seal");
            if line == barrier {
                break;
            }
        }
    })
    .await
    .expect("Manager did not reach the retirement seal boundary");
    child.start_kill().unwrap();
    assert_eq!(
        timeout(BOUND, child.wait())
            .await
            .unwrap()
            .unwrap()
            .signal(),
        Some(libc::SIGKILL)
    );

    let survivor_client = Client::with_uri_str(mongo_uri()).await.unwrap();
    let survivor_database = survivor_client.database(database.name());
    let (store, survivor) = open_manager(&survivor_database, SURVIVOR, relay).await;
    assert!(survivor.is_ready());
    if before_seal {
        assert_eq!(
            retirement_snapshot(&survivor_database, &sandbox).await,
            before
        );
        let request = RetireRequest {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: CRASH_OPERATION,
            member: SURVIVOR,
            now_ms: DateTime::now().timestamp_millis(),
        };
        assert!(matches!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Sealed(_)
        ));
    }
    let committed = retirement_snapshot(&survivor_database, &sandbox).await;
    assert!(committed.parent.get_bool("owner_slot_released").unwrap());
    assert_eq!(
        committed.quota.as_ref().unwrap().get_i64("fence").unwrap(),
        1
    );
    assert_eq!(
        committed.hierarchy["agents"][0].get_str("status").unwrap(),
        "deleted"
    );
    assert_eq!(
        committed.hierarchy["agent_commands"][0]
            .get_str("status")
            .unwrap(),
        "interrupted"
    );
    let receipt: RetirementReceipt = mongodb::bson::deserialize_from_document(
        committed
            .parent
            .get_document("retirement_seal")
            .unwrap()
            .get_document("receipt")
            .unwrap()
            .clone(),
    )
    .unwrap();
    assert_eq!(receipt.op_id, CRASH_OPERATION);
    assert_eq!(receipt.op_fence, 1);
    let request = RetireRequest {
        sandbox_id: &sandbox.id,
        owner: &sandbox.owner,
        op_id: "fixture-retried-delete",
        member: SURVIVOR,
        now_ms: DateTime::now().timestamp_millis(),
    };
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt.clone())
    );
    assert_eq!(
        retirement_snapshot(&survivor_database, &sandbox).await,
        committed
    );
    let target = RetireTarget {
        sandbox_id: &sandbox.id,
        owner: &sandbox.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        store
            .publish_retirement(&target, request.now_ms, RETENTION)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );

    let writer = store.outbox_debts();
    let candidates = writer
        .due_in(&[sandbox_shard_id(sandbox.id.as_str())], request.now_ms, 10)
        .await
        .unwrap();
    assert_eq!(candidates.len(), 3);
    let keys = DeterministicKeyTree::new(sandbox.id.as_str(), &receipt.op_id, receipt.op_fence);
    let homes = crate::sandbox::native_retire::original_home_targets(&seeded.home).unwrap();
    let [HomeReleaseTarget::Confirmed(original_home)] = homes.as_slice() else {
        panic!("fixture must own one confirmed native home");
    };
    for kind in [
        CompensationDebtKind::CredentialRevoke,
        CompensationDebtKind::ChannelUnbind,
        CompensationDebtKind::HomeStorageRelease,
    ] {
        let candidate = candidates
            .iter()
            .find(|candidate| candidate.kind == kind)
            .unwrap();
        assert_eq!(candidate.debt_key, keys.compensation_debt_key(kind));
        assert_eq!(candidate.origin_fence, Some(receipt.op_fence));
        assert_eq!(candidate.owner_id, sandbox.owner);
        match &candidate.payload {
            DebtPayload::Credentials(targets) if kind == CompensationDebtKind::CredentialRevoke => {
                assert_eq!(
                    targets.as_slice(),
                    &[CredentialTarget::Mint {
                        mint_op_id: ORIGINAL_MINT.into(),
                        provider_identity: "a".repeat(64),
                        request_digest: "b".repeat(64),
                    }]
                )
            }
            DebtPayload::Channels(targets) if kind == CompensationDebtKind::ChannelUnbind => {
                assert_eq!(targets, std::slice::from_ref(&channel))
            }
            DebtPayload::Home(target) if kind == CompensationDebtKind::HomeStorageRelease => {
                assert_eq!(target, original_home)
            }
            other => panic!("unexpected original settlement target: {other:?}"),
        }
        let ClaimOutcome::Claimed(claim) = writer
            .claim_in(candidate, SURVIVOR, request.now_ms, request.now_ms + 60_000)
            .await
            .unwrap()
        else {
            panic!("the survivor must claim the original debt");
        };
        assert_eq!(
            writer
                .finish_claim(
                    &claim,
                    AttemptResult::Settled {
                        evidence_id: format!("fixture-confirmed-{}", kind.as_str()),
                    },
                    request.now_ms
                )
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
    }
    let terminal = store
        .publish_retirement(&target, request.now_ms, RETENTION)
        .await
        .unwrap();
    let RetirementPublication::Retired { purge_after } = terminal else {
        panic!("all three original debts settled");
    };
    let settled = retirement_snapshot(&survivor_database, &sandbox).await;
    assert_eq!(settled.quota, committed.quota);
    assert_eq!(settled.hierarchy, committed.hierarchy);
    assert_eq!(settled.debts.len(), committed.debts.len());
    for (original, paid) in committed.debts.iter().zip(&settled.debts) {
        for key in ["_id", "op_id", "op_fence", "payload"] {
            assert_eq!(original.get(key), paid.get(key), "debt field {key}");
        }
        assert_eq!(paid.get_str("status").unwrap(), "settled");
    }
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Retired {
            receipt,
            purge_after
        }
    );
    assert_eq!(
        retirement_snapshot(&survivor_database, &sandbox).await,
        settled
    );
    assert!(
        timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err(),
        "whole retirement contacted the Agent receiver"
    );
    survivor.drain().await.unwrap();
    survivor_database.drop().await.unwrap();
}
