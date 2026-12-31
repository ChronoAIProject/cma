use std::io::Write;
use std::process::{Command, Stdio};

use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::owner_protocol::{SandboxTransportOwner, OWNER_PROTOCOL_VERSION};
use layer3_adapter::wire::v4::RuntimeIdentity;

pub(crate) fn owner(
    sandbox: &Sandbox,
    member: &str,
    epoch: u64,
    binding: &RuntimeBinding,
) -> SandboxTransportOwner {
    SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        instance_id: member.into(),
        epoch,
        runtime: RuntimeIdentity {
            sandbox_id: sandbox.id.to_string(),
            generation: binding.provision_generation.unwrap(),
            boot_id: binding.boot_id.clone().unwrap(),
            home_identity: sandbox
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
        },
    }
}

pub(crate) fn replacement(
    previous: &SandboxTransportOwner,
    epoch: u64,
    generation: u64,
) -> SandboxTransportOwner {
    let mut next = previous.clone();
    next.epoch = epoch;
    next.runtime.generation = generation;
    next.runtime.boot_id = "b".repeat(32);
    next
}

pub(crate) fn assert_replacement_authorized(
    previous: SandboxTransportOwner,
    next: SandboxTransportOwner,
) {
    assert_receiver_sequence_authorized(&[previous, next]);
}

pub(crate) fn assert_receiver_sequence_authorized(owners: &[SandboxTransportOwner]) {
    let harness = std::env::var_os("CHRONO_TEST_LAYER4_OWNERSHIP_BIN")
        .expect("set CHRONO_TEST_LAYER4_OWNERSHIP_BIN to the layer4-runtime test executable");
    let mut child = Command::new(harness)
        .args([
            "--exact",
            "manager_ownership::tests::sandbox_incarnation_contract",
            "--ignored",
            "--nocapture",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    serde_json::to_writer(&mut input, owners).unwrap();
    input.flush().unwrap();
    drop(input);
    let result = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        result.status.success()
            && stdout.contains("manager_ownership::tests::sandbox_incarnation_contract ... ok"),
        "Layer 4 replacement ownership contract failed\n{stdout}\n{stderr}"
    );
}

pub(crate) async fn admitted_revive(
    store: &crate::store::MongoSandboxStore,
    paused: &Sandbox,
    incumbent_epoch: u64,
) -> (SandboxTransportOwner, SandboxTransportOwner) {
    use layer2_core::sandbox::lifecycle::MajorOpKind;

    let operation = store
        .read_admitted_sandbox_operation(
            &paused.id,
            layer2_core::sandbox_shard_id(paused.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(operation.lease.op_kind, MajorOpKind::ReviveSandbox);
    let original = paused.retained_runtime_binding().unwrap();
    assert!(operation.runtime_generation > original.provision_generation.unwrap());
    let previous = owner(
        paused,
        &operation.lease.owner_member,
        incumbent_epoch,
        original,
    );
    let next = replacement(
        &previous,
        operation.owner_epoch,
        operation.runtime_generation,
    );
    let next = bind_admitted_replacement(store, &operation, original, &previous, next).await;
    (previous, next)
}

pub(crate) async fn bind_admitted_replacement(
    store: &crate::store::MongoSandboxStore,
    ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
    source: &RuntimeBinding,
    previous: &SandboxTransportOwner,
    next: SandboxTransportOwner,
) -> SandboxTransportOwner {
    use cma_core_store::sandbox_transactions::receiver_incarnation::ReceiverIncarnationTarget;
    use layer2_core::sandbox::store::SandboxStore;
    use layer3_adapter::owner_protocol::{SandboxOwnerRecord, SandboxOwnerWatermark};

    let sandbox = store.get_sandbox(&ctx.sandbox_id).await.unwrap().unwrap();
    let reservation = store
        .reserve_receiver_incarnation(
            ctx,
            ReceiverIncarnationTarget {
                revision: sandbox.revision,
                runtime_id: &source.runtime_id,
                generation: next.runtime.generation,
                home_identity: &next.runtime.home_identity,
            },
        )
        .await
        .unwrap();
    let handle = layer3_adapter::RuntimeHandle::new(&source.runtime_id);
    assert!(!store
        .bound_receiver_matches(ctx, &handle, &next.runtime)
        .await
        .unwrap());
    let watermark = SandboxOwnerWatermark {
        receiver: next.runtime.clone(),
        record: SandboxOwnerRecord::Present {
            owner: previous.clone(),
            retired: false,
        },
    };
    let bound = store
        .bind_receiver_incarnation(
            ctx,
            &reservation,
            &source.runtime_id,
            &next.runtime,
            Some(&watermark),
        )
        .await
        .unwrap();
    assert!(bound.epoch > previous.epoch);
    assert_eq!(bound.runtime, next.runtime);
    let ctx = store
        .refresh_incarnation_context(ctx)
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .bound_receiver_matches(&ctx, &handle, &bound.runtime)
        .await
        .unwrap());
    bound
}

pub(crate) async fn seed_owner_epoch(
    client: &mongodb::Client,
    database: &str,
    sandbox: &Sandbox,
    epoch: i64,
) {
    use mongodb::bson::doc;
    assert_eq!(
        client
            .database(database)
            .collection::<mongodb::bson::Document>("sandboxes")
            .update_one(
                doc! {"_id": sandbox.id.as_str()},
                doc! {"$set": {"owner_epoch": epoch}},
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
}
