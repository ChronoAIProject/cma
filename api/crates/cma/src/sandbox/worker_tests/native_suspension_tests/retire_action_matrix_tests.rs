use super::*;
use layer2_core::sandbox::{
    SandboxLifecycleAction, SandboxLifecycleResult, SandboxRotationIdentity,
};
use layer3_adapter::agent_sandbox::NativePoolControl;

#[tokio::test]
async fn advertised_retire_matches_owner_delete_for_every_status_and_operation_kind() {
    use SandboxStatus::*;
    let statuses = [
        Provisioning,
        Installing,
        Active,
        Pausing,
        Paused,
        Reviving,
        CredentialRotating,
        Rotating,
        Failed,
        Retiring,
        Retired,
    ];
    for status in statuses {
        for kind in ["none", "pause", "revive", "image_rotation"] {
            let mut f = Fixture::native().await;
            let created = f.harness.create().await;
            let mut now = start_time(&created);
            let active = f
                .drive(&created.id, &mut now, Active, &runtime_image())
                .await;
            f.harness.adapter = f.adapter(&runtime_image());
            crate::sandbox::runtime_attachment::adopt_bound_runtime(
                f.harness.adapter.as_ref(),
                &active,
                "test",
            )
            .await
            .unwrap();
            let mut candidate = active.clone();
            match kind {
                "pause" => candidate.begin_pause(rfc3339_at(now), None).unwrap(),
                "revive" => {
                    candidate = f.pause(&active, &mut now).await;
                    candidate
                        .begin_revive(SandboxReviveCause::ExplicitRequest, rfc3339_at(now))
                        .unwrap();
                }
                "image_rotation" => {
                    let identity = SandboxRotationIdentity::capture(&candidate, &[]).unwrap();
                    candidate
                        .begin_image_rotation("image-v2".into(), identity, rfc3339_at(now))
                        .unwrap();
                }
                _ => {}
            }
            candidate.status = status;
            candidate.failure = (status == Failed).then(|| layer2_core::sandbox::TypedFailure {
                class: "restore_failed".into(),
                detail: "Reopen rejected".into(),
            });
            if status == Paused {
                candidate.runtime = None;
            }
            if status == Retired {
                candidate.retired_at = Some(rfc3339_at(now));
            }
            let valid = candidate.validate().is_ok();
            let result =
                SandboxLifecycleResult::observe(&candidate, Some(&rfc3339_at(now)), now, true);
            let has_result = result.is_some();
            let advertised =
                result.is_some_and(|value| value.actions.contains(&SandboxLifecycleAction::Retire));
            let mut proposed = candidate.clone();
            let admitted = valid
                && proposed.begin_retirement(rfc3339_at(now)).is_ok()
                && proposed.validate().is_ok();
            assert_eq!(advertised, has_result && admitted, "{status:?}/{kind}");
            if !admitted {
                assert!(!advertised, "{status:?}/{kind}");
                continue;
            }
            if !advertised {
                continue;
            } // No lifecycle result on a settled state.
            let current = f.harness.stored(&active.id).await;
            candidate.revision = current.revision + 1;
            f.harness
                .store
                .save_sandbox(current.revision, candidate.clone())
                .await
                .unwrap();
            let owner = caller("owner", [Capability::DeleteOwnSandbox]);
            let deleting = f
                .harness
                .service
                .delete(&owner, &candidate.id)
                .await
                .unwrap();
            assert_eq!(deleting.status, Retiring, "{status:?}/{kind}");
            assert!(deleting.lifecycle.operation.is_none());
            assert!(deleting.work.lease.is_none());
            let retired = f
                .drive(&candidate.id, &mut now, Retired, &runtime_image())
                .await;
            assert!(retired.work.lease.is_none());
            assert!(retired.runtime.is_none());
            assert!(retired.lifecycle.home.as_ref().unwrap().released);
            assert!(f
                .adapter(&runtime_image())
                .runtime_inventory()
                .await
                .unwrap()
                .is_empty());
            assert!(f
                .backend
                .pools
                .as_ref()
                .unwrap()
                .inventory_claims()
                .await
                .unwrap()
                .is_empty());
            assert_eq!(
                f.harness
                    .service
                    .delete(&owner, &candidate.id)
                    .await
                    .unwrap(),
                retired
            );
        }
    }
}

mod b5b_mongo_contracts {
    use super::super::retirement_case6::{open_manager, seed_accepted_mint};
    use super::*;
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication, RetirementReceipt,
    };
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use crate::store::outbox_debts::{
        AttemptResult, ClaimOutcome, CredentialTarget, DebtPayload, HomeReleaseTarget,
        WriteDisposition,
    };
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::{AgentStore, SandboxStore};
    use layer2_core::{
        sandbox_shard_id, AgentId, CompensationDebtKind, DeterministicKeyTree, OutboxStatus,
    };
    use mongodb::{bson::DateTime, Client};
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
    const CRASH_SANDBOX: &str = "sbx_b5b_process_loss";
    const CRASH_MEMBER: &str = "fixture-retire-child";
    const SURVIVOR: &str = "fixture-retire-survivor";
    const CRASH_OPERATION: &str = "fixture-owner-delete";
    const ORIGINAL_MINT: &str = "fixture-original-mint";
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
        {
            let mut output = std::io::stdout().lock();
            writeln!(output, "\nretirement seal committed").unwrap();
            output.flush().unwrap();
        }
        std::future::pending::<()>().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b5b_process_loss_after_seal_replays_three_debts_and_no_receiver_close() {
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
        seed_accepted_mint(&database, &sandbox, ORIGINAL_MINT).await;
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
        let test = concat!(
            module_path!(),
            "::b5b_process_loss_after_seal_replays_three_debts_and_no_receiver_close"
        );
        let mut child = Command::new(std::env::current_exe().unwrap())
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
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        assert_ne!(child.id().unwrap(), std::process::id());
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        timeout(BOUND, async {
            loop {
                let line = lines
                    .next_line()
                    .await
                    .unwrap()
                    .expect("Manager exited before confirming the seal");
                if line == "retirement seal committed" {
                    break;
                }
            }
        })
        .await
        .expect("Manager did not confirm the retirement seal");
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
                DebtPayload::Credentials(targets)
                    if kind == CompensationDebtKind::CredentialRevoke =>
                {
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
}
