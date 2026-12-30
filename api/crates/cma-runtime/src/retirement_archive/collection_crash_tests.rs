use super::*;
use crate::mutation_ledger::{
    Descendants, Mutation, MutationEntry, MutationLifetime, MutationOutcome, MutationScope,
};
use cma_runtime_wire::wire::v4::{MutationRefusal, PurgeAgentSlotReceipt};

#[tokio::test]
async fn collection_process_exit_before_and_after_ack_reopens_for_exact_completion() {
    for stop in ["source", "ack"] {
        let fixture = Fixture::new();
        let intent = fixture.intent("selected", true).await;
        let archive = fixture.collection(true).await;
        let reference = intent.retain(&archive).await;
        intent.prepare(&archive).await;
        archive.close().await.unwrap();
        let input = serde_json::to_vec(&(
            &intent.binding,
            &reference,
            &intent.proof.source_sha256,
            &intent.proof.observation_sha256,
            intent.proof.records,
        ))
        .unwrap();
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(fixture.root.join("completion-input.json"))
            .unwrap();
        file.write_all(&input).unwrap();
        file.sync_all().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "retirement_archive::tests::completion_tests::crash::collection_crash_helper",
                "--ignored",
            ])
            .env("CMA_TEST_COLLECTION_ROOT", &fixture.root)
            .env("CMA_TEST_COLLECTION_STOP", stop)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(79),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let archive = fixture.collection(false).await;
        let awaiting_ack = stop == "source";
        assert_eq!(archive.require_ready().await.is_err(), awaiting_ack);
        assert_eq!(
            archive
                .pending_collection(intent.binding.clone())
                .await
                .unwrap(),
            awaiting_ack.then(|| reference.clone())
        );
        assert_eq!(
            archive
                .read_collection(intent.binding.clone(), reference.clone())
                .await
                .unwrap()
                .originals(),
            intent.bytes.each_ref().map(Vec::as_slice)
        );
        let indexed = archive.verify_indexed(intent.proof.clone()).await.unwrap();
        assert_eq!(indexed.records, u64::from(intent.proof.records));
        assert_eq!(indexed.complete, !awaiting_ack);
        let durable_receipt = archive
            .collection_completion(intent.binding.clone(), reference.clone())
            .await
            .unwrap();
        assert_eq!(durable_receipt.is_none(), awaiting_ack);
        archive.close().await.unwrap();
        let source = fixture.source(false).await;
        let before = source.snapshot().await.unwrap();
        assert_eq!((before.operations, before.authority), (0, 0));
        source.close().await.unwrap();
        let first = fixture.finish(&intent, reference.clone()).await;
        assert_eq!(first.source_sha256, intent.proof.source_sha256);
        assert_eq!(first.before_revision, intent.context.revision().unwrap());
        assert_eq!(
            first.after_revision,
            u64::try_from(before.revision).unwrap()
        );
        if let Some(durable_receipt) = durable_receipt {
            assert_eq!(durable_receipt, first);
        }
        assert_eq!(fixture.finish(&intent, reference).await, first);
        let source = fixture.source(false).await;
        assert_eq!(source.snapshot().await.unwrap(), before);
        source.close().await.unwrap();
    }
}

#[tokio::test]
async fn v4_indexed_retirement_readback_preserves_authority_after_ring_trim() {
    for awaiting_ack in [true, false] {
        verify_retirement_after_ring_trim(awaiting_ack).await;
    }
}

async fn verify_retirement_after_ring_trim(awaiting_ack: bool) {
    let fixture = Fixture::new();
    let intent = fixture.intent("selected", true).await;
    let archive = fixture.collection(true).await;
    let reference = intent.retain(&archive).await;
    intent.prepare(&archive).await;
    archive.close().await.unwrap();
    let original = if awaiting_ack {
        let failure = complete_checked(
            fixture.collection(false).await,
            fixture.source(false).await,
            intent.binding.clone(),
            reference.clone(),
            intent.proof.clone(),
            (),
            |at| {
                if matches!(at, CollectionBoundary::SourceCommitted) {
                    return Err(storage_error());
                }
                Ok(())
            },
        )
        .await;
        assert!(failure.is_err());
        None
    } else {
        Some(fixture.finish(&intent, reference.clone()).await)
    };
    let original_rows = intent
        .rows
        .iter()
        .map(|row| row.encode(&fixture.config).unwrap())
        .collect::<Vec<_>>();

    let historical = fixture.source(false).await;
    let store_id = historical.store_id().await.unwrap();
    historical.close().await.unwrap();
    let runtime_path = fixture.root.join("bounded");
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&runtime_path)
        .unwrap();
    for file in ["ledger.sqlite3", "emergency.reserve", "writer.lock"] {
        std::fs::copy(
            fixture.root.join("active").join(file),
            runtime_path.join(file),
        )
        .unwrap();
    }
    Ledger::upgrade_staged_indexed_copy(
        runtime_path.clone(),
        fixture.config.clone(),
        32_768,
        store_id.clone(),
    )
    .await
    .unwrap();
    let mut config = fixture.config.clone();
    config.generation += 1;
    let runtime = Ledger::open(runtime_path.clone(), config.clone(), false, 32_768)
        .await
        .unwrap();
    assert_eq!(runtime.store_id().await.unwrap(), store_id);
    let pending = synthetic_mutation(1, "open_agent_complete");
    let pending_permit = runtime
        .admit_mutation(1, pending.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        runtime
            .begin_mutation(&pending_permit)
            .await
            .unwrap()
            .unwrap(),
        MutationEntry::New
    ));
    let bounded_path = fixture.root.join("bounded-retirement");
    let bounded_id = uuid::Uuid::new_v4().to_string();
    let bounded_archive = Archive::open_version(
        bounded_path.clone(),
        config.clone(),
        bounded_id.clone(),
        true,
        256,
        Version::Bounded,
    )
    .await
    .unwrap();
    assert!(bounded_archive
        .prepare_bounded_retirement_evidence(&runtime, store_id.clone(), pending.clone())
        .await
        .is_err());
    let mut retained = None;
    for fence in 1..=257 {
        let mutation = synthetic_purge(fence);
        let receipt = PurgeAgentSlotReceipt {
            rt_op_id: mutation.rt_op_id.clone(),
            slot: AgentSlot::new("successor"),
        };
        let permit = runtime
            .admit_mutation(fence, mutation)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            runtime.begin_mutation(&permit).await.unwrap().unwrap(),
            MutationEntry::New
        ));
        if fence == 1 {
            assert!(bounded_archive
                .prepare_bounded_retirement_evidence(&runtime, store_id.clone(), synthetic_purge(1))
                .await
                .is_err());
        }
        runtime
            .finish_mutation(
                &permit,
                MutationOutcome::Completed {
                    receipt: serde_json::to_value(receipt).unwrap(),
                },
            )
            .await
            .unwrap()
            .unwrap();
        if fence == 1 {
            let prepared = bounded_archive
                .prepare_bounded_retirement_evidence(&runtime, store_id.clone(), synthetic_purge(1))
                .await
                .unwrap();
            let reference = prepared.reference().clone();
            bounded_archive
                .publish_bounded_retirement_evidence(prepared)
                .await
                .unwrap();
            let evidence = bounded_archive
                .read_bounded_retirement_evidence(reference.clone(), synthetic_purge(1))
                .await
                .unwrap();
            assert_eq!(
                evidence.receipt(),
                &PurgeAgentSlotReceipt {
                    rt_op_id: synthetic_purge(1).rt_op_id,
                    slot: AgentSlot::new("successor")
                }
            );
            let bytes = evidence.encode().unwrap();
            assert_eq!(reference.sha256, format!("{:x}", Sha256::digest(&bytes)));
            assert_eq!(
                reference.active_revision,
                runtime.snapshot().await.unwrap().revision as u64
            );
            retained = Some((reference, bytes));
        }
    }
    bounded_archive.close().await.unwrap();
    runtime.reclaim_receipt_pages().await.unwrap();
    runtime.close().await.unwrap();
    let runtime = Ledger::open(runtime_path, config.clone(), false, 32_768)
        .await
        .unwrap();
    assert_eq!(runtime.store_id().await.unwrap(), store_id);
    assert!(runtime
        .read_bounded_retirement_evidence(store_id.clone(), synthetic_purge(1))
        .await
        .is_err());
    let bounded_archive = Archive::open_version(
        bounded_path,
        config.clone(),
        bounded_id,
        false,
        256,
        Version::Bounded,
    )
    .await
    .unwrap();
    let (bounded_reference, bounded_bytes) = retained.unwrap();
    let evidence = bounded_archive
        .read_bounded_retirement_evidence(bounded_reference.clone(), synthetic_purge(1))
        .await
        .unwrap();
    assert_eq!(evidence.encode().unwrap(), bounded_bytes);
    assert_eq!(
        evidence.active_revision(),
        bounded_reference.active_revision
    );
    assert!(runtime.snapshot().await.unwrap().revision as u64 > evidence.active_revision());
    assert!(bounded_archive
        .read_bounded_retirement_evidence(bounded_reference.clone(), synthetic_purge(2))
        .await
        .is_err());
    let mut changed_reference = bounded_reference.clone();
    changed_reference.store_id = uuid::Uuid::new_v4().to_string();
    assert!(bounded_archive
        .read_bounded_retirement_evidence(changed_reference, synthetic_purge(1))
        .await
        .is_err());
    let mut changed_reference = bounded_reference.clone();
    changed_reference.active_revision += 1;
    assert!(bounded_archive
        .read_bounded_retirement_evidence(changed_reference, synthetic_purge(1))
        .await
        .is_err());
    let mut changed_mutation = synthetic_purge(1);
    changed_mutation.originating_fence = 2;
    assert!(bounded_archive
        .read_bounded_retirement_evidence(bounded_reference, changed_mutation)
        .await
        .is_err());
    assert!(bounded_archive.require_ready().await.is_err());
    bounded_archive.close().await.unwrap();
    assert!(matches!(
        runtime.admit_mutation(1, synthetic_purge(1)).await.unwrap(),
        Err(MutationRefusal::StaleFence { current_fence: 257 })
    ));
    assert_eq!(
        runtime
            .admit_mutation(258, synthetic_purge(1))
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_receipt_evicted"
    );
    let latest = synthetic_purge(257);
    let expected = PurgeAgentSlotReceipt {
        rt_op_id: latest.rt_op_id.clone(),
        slot: AgentSlot::new("successor"),
    };
    let permit = runtime.admit_mutation(258, latest).await.unwrap().unwrap();
    let MutationEntry::Settled(MutationOutcome::Completed { receipt }) =
        runtime.begin_mutation(&permit).await.unwrap().unwrap()
    else {
        panic!("newest purge receipt did not survive ring trim");
    };
    assert_eq!(
        serde_json::from_value::<PurgeAgentSlotReceipt>(receipt).unwrap(),
        expected
    );
    let pending_permit = runtime.admit_mutation(258, pending).await.unwrap().unwrap();
    assert!(matches!(
        runtime
            .begin_mutation(&pending_permit)
            .await
            .unwrap()
            .unwrap(),
        MutationEntry::Started
    ));
    runtime.close().await.unwrap();

    let archive = Archive::open_version(
        fixture.path.clone(),
        config,
        fixture.id.clone(),
        false,
        32_768,
        Version::Collection,
    )
    .await
    .unwrap();
    assert_eq!(
        archive
            .pending_collection(intent.binding.clone())
            .await
            .unwrap(),
        awaiting_ack.then(|| reference.clone())
    );
    let source_context = intent.context.clone();
    let historical_config = fixture.config.clone();
    let mut rows = original_rows.into_iter();
    let readback = archive
        .visit_indexed_sources(intent.proof.clone(), move |context, row| {
            assert!(context == &source_context);
            assert_eq!(
                row.encode(&historical_config).unwrap(),
                rows.next().unwrap()
            );
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(readback.records, u64::from(intent.proof.records));
    assert_eq!(readback.complete, !awaiting_ack);
    assert_eq!(
        archive
            .authorize(&[fixture.records("selected").0])
            .await
            .unwrap_err()
            .code,
        "mutation_resource_retired"
    );
    assert_eq!(
        archive
            .collection_completion(intent.binding.clone(), reference.clone())
            .await
            .unwrap(),
        original
    );
    assert_eq!(archive.require_ready().await.is_err(), awaiting_ack);
    archive.close().await.unwrap();
    if awaiting_ack {
        let original = fixture.finish(&intent, reference.clone()).await;
        let archive = fixture.collection(false).await;
        assert_eq!(
            archive
                .collection_completion(intent.binding, reference)
                .await
                .unwrap(),
            Some(original)
        );
        archive.require_ready().await.unwrap();
        archive.close().await.unwrap();
    }
}

fn synthetic_purge(originating_fence: u64) -> Mutation {
    synthetic_mutation(originating_fence, "purge_agent_slot")
}

fn synthetic_mutation(originating_fence: u64, action: &'static str) -> Mutation {
    let rt_op_id = format!(
        "{:x}",
        Sha256::digest(format!("successor:{action}:{originating_fence}"))
    );
    let fingerprint = Sha256::digest(format!("synthetic purge request {rt_op_id}"));
    Mutation {
        scope: MutationScope::AgentSlot {
            workspace: "workspace".into(),
            slot: "successor".into(),
        },
        action,
        rt_op_id,
        originating_fence,
        fingerprint: fingerprint.into(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Runtime {
            boot_id: "a".repeat(32),
        },
        historical_workspace: Some("workspace".into()),
        historical_worktree: Some("successor".into()),
    }
}

#[test]
#[ignore = "invoked by the parent process-exit test"]
fn collection_crash_helper() {
    let root = PathBuf::from(std::env::var("CMA_TEST_COLLECTION_ROOT").unwrap());
    let stop = std::env::var("CMA_TEST_COLLECTION_STOP").unwrap();
    let (binding, reference, source_sha256, observation_sha256, records): (
        LedgerBindingV1,
        CollectionReference,
        String,
        String,
        u32,
    ) = serde_json::from_slice(&std::fs::read(root.join("completion-input.json")).unwrap())
        .unwrap();
    let mut config = RuntimeConfig::for_test(root.join("runtime"));
    config.home_identity = Some("a".repeat(43));
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async move {
            let archive = Archive::open_version(
                root.join("archive"),
                config.clone(),
                binding.archive_id.clone(),
                false,
                32_768,
                Version::Collection,
            )
            .await
            .unwrap();
            let ledger =
                Ledger::open_historical_fixture(root.join("active"), config, false, 32_768)
                    .await
                    .unwrap();
            let proof = GroupProof {
                key: reference.group_key.clone(),
                source_sha256,
                observation_sha256,
                records,
            };
            complete_checked(archive, ledger, binding, reference, proof, (), move |at| {
                if (stop == "source" && matches!(at, CollectionBoundary::SourceCommitted))
                    || (stop == "ack" && matches!(at, CollectionBoundary::Acknowledged))
                {
                    std::process::exit(79);
                }
                Ok(())
            })
            .await
            .unwrap();
        });
    panic!("child did not reach its commit boundary");
}
