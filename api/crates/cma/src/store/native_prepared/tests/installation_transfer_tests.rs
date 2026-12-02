use super::*;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer3_adapter::wire::v4::{BootstrapPreparedRuntimeReceipt, CommandPlan};
use sha2::{Digest, Sha256};

// Pinned v4 Bootstrap receipt for the managed default's empty command batch.
const BOOTSTRAP_DIGEST: &str = "8cef7316277f829b941ef8554c5f86206e9d7533515d3e7bec6e64e0c8eee9b6";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn installation_transfer_digest_requires_exact_claimed_owner_and_runtime() {
    let (client, name, store) = database().await;
    open_ready_fixture::install_admission_routing(&store);
    let mut plan = plan();
    plan.warm.reaches = vec![ServiceId::new("scope-a"), ServiceId::new("scope-b")];
    let install = CommandPlan {
        commands: plan.warm.profile.content.software_install_commands.clone(),
        timeout_seconds: plan.warm.execution.command_timeout_seconds,
        total_timeout_seconds: plan.warm.execution.total_timeout_seconds,
        output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
    };
    assert!(install.commands.is_empty());
    let expected_digest = format!(
        "{:x}",
        Sha256::new()
            .chain_update(b"chrono.install.request.v2\0")
            .chain_update(install.timeout_seconds.to_be_bytes())
            .chain_update(install.total_timeout_seconds.to_be_bytes())
            .chain_update(install.output_limit_bytes.to_be_bytes())
            .chain_update(0_u32.to_be_bytes())
            .finalize()
    );
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(&store).await;
    let claim = store
        .claim_native_prepared_work(LATER, &lease_deadline())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.record.id, record.payload.id);
    let receipt = BootstrapPreparedRuntimeReceipt {
        rt_op_id: DeterministicKeyTree::new(
            claim.record.id.as_str(),
            claim.operation_id(),
            claim.originating_fence(),
        )
        .supervisor_operation_key("bootstrap_prepared_runtime")
        .to_string(),
        install_request_sha256: BOOTSTRAP_DIGEST.into(),
        install_commands: vec![],
    };
    assert_eq!(receipt.install_request_sha256, expected_digest);
    assert_eq!(receipt.install_commands.len(), install.commands.len());
    let mut completed = claim.record.clone();
    completed.installed_request_sha256 = Some(receipt.install_request_sha256);
    store
        .finish_native_prepared_work(&claim, completed, LATER, LATER)
        .await
        .unwrap();
    let admission = admission(&store, &plan, "owner-a", "installation-proof").await;
    assert!(store
        .completed_installation_digest(&admission.sandbox)
        .await
        .unwrap()
        .is_none());
    let SandboxAdmissionResult::Created(sandbox) =
        admit_at(&store, admission, LATER).await.unwrap()
    else {
        panic!("fresh admission")
    };
    assert_eq!(sandbox.id, record.payload.id);
    let expected_digest = expected_digest.as_str();
    assert_eq!(expected_digest.len(), 64);
    assert_eq!(
        store
            .completed_installation_digest(&sandbox)
            .await
            .unwrap()
            .as_deref(),
        Some(expected_digest)
    );
    let mut same_scope = sandbox.clone();
    same_scope.credential.reaches.reverse();
    same_scope
        .credential
        .reaches
        .push(ServiceId::new("scope-a"));
    assert_eq!(
        store
            .completed_installation_digest(&same_scope)
            .await
            .unwrap(),
        Some(expected_digest.to_owned())
    );
    for mismatch in 0..17 {
        let mut foreign = sandbox.clone();
        match mismatch {
            0 => foreign.owner = SubjectId::new("another-owner"),
            1 => {
                foreign.origin = SandboxOrigin::Lifecycle {
                    operation_id: "another-operation".into(),
                }
            }
            2 => foreign.profile.id = layer2_core::SandboxProfileId("another-profile".into()),
            3 => foreign.runtime.as_mut().unwrap().runtime_id = "another-runtime".into(),
            4 => foreign.runtime.as_mut().unwrap().provision_generation = Some(2),
            5 => foreign.runtime.as_mut().unwrap().runtime_version = "another-image".into(),
            6 => foreign.runtime.as_mut().unwrap().boot_id = Some("c".repeat(32)),
            7 => {
                foreign
                    .lifecycle
                    .home
                    .as_mut()
                    .unwrap()
                    .receipt
                    .as_mut()
                    .unwrap()
                    .storage_generation = "replacement-pvc".into()
            }
            8 => {
                foreign
                    .work
                    .execution
                    .as_mut()
                    .unwrap()
                    .command_timeout_seconds += 1
            }
            9 => foreign
                .credential
                .reaches
                .push(ServiceId::new("another-scope")),
            10 => foreign.credential.key_generation = 1,
            11 => foreign.hydrate_operation_lease(None),
            12 => foreign.lifecycle.home.as_mut().unwrap().native_pool = None,
            13 => {
                foreign
                    .lifecycle
                    .home
                    .as_mut()
                    .unwrap()
                    .native_pool
                    .as_mut()
                    .unwrap()
                    .claim
                    .as_mut()
                    .unwrap()
                    .uid = "replacement-claim".into()
            }
            14 => foreign.lifecycle.home = None,
            15 => foreign.runtime = None,
            _ => foreign.origin = SandboxOrigin::Manual,
        }
        assert!(
            store
                .completed_installation_digest(&foreign)
                .await
                .unwrap()
                .is_none(),
            "mismatch {mismatch}"
        );
    }
    // Admission changes bound_at; it does not change the prepared process.
    let mut same_process = sandbox.clone();
    let rebound = same_process.runtime.as_mut().unwrap();
    rebound.bound_at = "2026-09-05T00:01:01Z".into();
    assert_ne!(rebound.bound_at, sandbox.runtime.as_ref().unwrap().bound_at);
    assert_eq!(
        store
            .completed_installation_digest(&same_process)
            .await
            .unwrap(),
        Some(expected_digest.to_owned())
    );
    // A new store/replica recovers the proof entirely from durable authority.
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        reopened
            .completed_installation_digest(&sandbox)
            .await
            .unwrap()
            .as_deref(),
        Some(expected_digest)
    );
    client.database(&name).drop().await.unwrap();
}
