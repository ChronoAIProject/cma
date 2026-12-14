use super::*;

use crate::hosted::memory::lifecycle_tests::{bootstrap_request, envelope, fixture};
use crate::hosted::{with_acknowledged_sandbox_owner, HostedBackend};
use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use crate::wire::v4::{BootstrapRuntimeRequest, CredentialPlan, RotateCredentialPayload};
use crate::SandboxAdapter;
use serde_json::json;

#[tokio::test]
async fn credential_rotations_keep_their_own_fence_below_runtime_operations() {
    let (adapter, _, handle, receiver) = fixture().await;
    let mut bootstrap = bootstrap_request(&receiver, "fixture-credential-scope");
    bootstrap.authority_fence = 1;
    bootstrap.provenance.as_mut().unwrap().originating_fence = 1;
    let bootstrapped = adapter
        .bootstrap_runtime(&handle, &bootstrap)
        .await
        .unwrap();

    // Each active rotation uses its custody generation as fence and origin.
    let rotation = |generation: u64| {
        envelope(
            &receiver,
            None,
            generation,
            RotateCredentialPayload {
                rt_op_id: format!("{generation:064x}"),
                credential: CredentialPlan {
                    github_public_only: false,
                    value: crate::RuntimeCredential::new("fixture-rotated-credential"),
                    custody_generation: Some(generation),
                    github_route: None,
                },
            },
        )
    };
    for generation in [2, 3] {
        let rotated = adapter
            .rotate_credential(&handle, &rotation(generation))
            .await
            .unwrap();
        assert_eq!(rotated.authority_fence, generation);
        assert!(rotated.receipt.installed);
    }
    let stale = adapter.rotate_credential(&handle, &rotation(2)).await;
    assert!(
        matches!(stale, Err(AdapterError::StaleFence { current_fence: 3 })),
        "{stale:?}"
    );

    // A later runtime operation at fence 2 is not fenced by credential rotations.
    bootstrap.authority_fence = 2;
    let replayed = adapter
        .bootstrap_runtime(&handle, &bootstrap)
        .await
        .unwrap();
    assert_eq!(replayed.authority_fence, 2);
    assert_eq!(replayed.receipt, bootstrapped.receipt);
}

#[tokio::test]
async fn credential_rotation_from_wrong_incarnation_leaves_observers_and_credential_untouched() {
    let (adapter, backend, handle, receiver) = fixture().await;
    backend.record_credential_requests();
    let bootstrap = bootstrap_request(&receiver, "fixture-initial-credential");
    adapter
        .bootstrap_runtime(&handle, &bootstrap)
        .await
        .unwrap();
    let mutations = backend.sandbox_mutations();
    let original_credential = &bootstrap.request.credential;
    assert_eq!(
        backend.runtimes.lock().await[&handle].credential.as_ref(),
        Some(original_credential)
    );
    let rotation = envelope(
        &receiver,
        None,
        bootstrap.authority_fence + 1,
        RotateCredentialPayload {
            rt_op_id: state::digest(b"wrong-incarnation-rotation"),
            credential: CredentialPlan {
                github_public_only: false,
                value: crate::RuntimeCredential::new("fixture-new-credential"),
                custody_generation: Some(original_credential.custody_generation.unwrap() + 1),
                github_route: None,
            },
        },
    );
    let owner = SandboxOwnerAcknowledgement {
        owner: SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: receiver,
            instance_id: "fixture-member".into(),
            epoch: 1,
        },
    };
    let mut wrong = owner.clone();
    wrong.owner.runtime.generation += 1;
    assert_eq!(
        with_acknowledged_sandbox_owner(
            &handle,
            &wrong,
            adapter.rotate_credential(&handle, &rotation)
        )
        .await,
        Err(AdapterError::AccessRevoked)
    );
    assert!(backend.rotate_credential_requests().is_empty());
    assert_eq!(backend.sandbox_mutations(), mutations);
    assert_eq!(
        backend.runtimes.lock().await[&handle].credential.as_ref(),
        Some(original_credential)
    );

    let admitted = with_acknowledged_sandbox_owner(
        &handle,
        &owner,
        adapter.rotate_credential(&handle, &rotation),
    )
    .await
    .unwrap();
    assert!(admitted.receipt.installed);
    assert_eq!(
        backend.rotate_credential_requests(),
        vec![(handle.clone(), rotation.clone())]
    );
    assert_eq!(
        &backend.sandbox_mutations()[mutations.len()..],
        &[("rotate_credential", Some(owner.owner))]
    );
    assert_eq!(
        backend.runtimes.lock().await[&handle].credential.as_ref(),
        Some(&rotation.request.credential)
    );
}

#[tokio::test]
async fn in_memory_credential_requests_without_live_provenance_leave_observers_untouched() {
    let (_, backend, handle, receiver) = fixture().await;
    backend.record_credential_requests();
    let bootstrap = bootstrap_request(&receiver, "receiver-provenance-bootstrap");
    backend
        .bootstrap_runtime(&handle, &bootstrap)
        .await
        .unwrap();
    let bootstraps = backend.bootstrap_requests();
    let mutations = backend.sandbox_mutations();
    assert_eq!(bootstraps, vec![(handle.clone(), bootstrap.clone())]);
    assert_eq!(mutations.last(), Some(&("bootstrap", None)));
    assert!(backend.bootstrap_sandbox_owners().is_empty());

    let rotation = envelope(
        &receiver,
        None,
        bootstrap.authority_fence + 1,
        RotateCredentialPayload {
            rt_op_id: state::digest(b"receiver-provenance-rotation"),
            credential: CredentialPlan {
                github_public_only: false,
                value: crate::RuntimeCredential::new("fixture-new-credential"),
                custody_generation: Some(2),
                github_route: None,
            },
        },
    );
    let mut stale_receiver = receiver;
    stale_receiver.generation += 1;
    let stale_owner = SandboxOwnerAcknowledgement {
        owner: SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: stale_receiver.clone(),
            instance_id: "fixture-member".into(),
            epoch: 1,
        },
    };
    let mut invalid_bootstrap = bootstrap.clone();
    invalid_bootstrap.provenance.as_mut().unwrap().runtime = stale_receiver.clone();
    let mut invalid_rotation = rotation;
    invalid_rotation.provenance.as_mut().unwrap().runtime = stale_receiver;
    with_acknowledged_sandbox_owner(&handle, &stale_owner, async {
        assert_eq!(
            backend.bootstrap_runtime(&handle, &invalid_bootstrap).await,
            Err(AdapterError::AccessRevoked)
        );
        assert_eq!(
            backend.rotate_credential(&handle, &invalid_rotation).await,
            Err(AdapterError::AccessRevoked)
        );
    })
    .await;

    invalid_bootstrap.provenance = None;
    invalid_rotation.provenance = None;
    assert!(matches!(
        backend.bootstrap_runtime(&handle, &invalid_bootstrap).await,
        Err(AdapterError::Rejected(message)) if message.contains("receiver provenance")
    ));
    assert!(matches!(
        backend.rotate_credential(&handle, &invalid_rotation).await,
        Err(AdapterError::Rejected(message)) if message.contains("receiver provenance")
    ));
    assert_eq!(backend.bootstrap_requests(), bootstraps);
    assert!(backend.bootstrap_sandbox_owners().is_empty());
    assert!(backend.rotate_credential_requests().is_empty());
    assert_eq!(backend.sandbox_mutations(), mutations);
    assert_eq!(
        backend.runtimes.lock().await[&handle].credential.as_ref(),
        Some(&bootstrap.request.credential)
    );
}

#[tokio::test]
async fn legacy_restart_binding_is_refused_before_fence_or_replay_admission() {
    let (adapter, backend, handle, receiver) = fixture().await;
    let request = bootstrap_request(&receiver, "fixture-legacy-binding");
    let mut invalid = serde_json::to_value(&request).unwrap();
    invalid["authority_fence"] = json!(5);
    invalid["restart_runtime"] = json!({
        "runtime": {
            "sandbox_id": receiver.sandbox_id,
            "generation": receiver.generation,
            "home_identity": receiver.home_identity,
        },
        "boot_id": receiver.boot_id,
    });
    let invalid = serde_json::to_string(&invalid).unwrap();
    let expect_decode_refusal = || {
        let error = serde_json::from_str::<BootstrapRuntimeRequest>(&invalid).unwrap_err();
        assert!(error
            .to_string()
            .contains("unknown field `restart_runtime`"));
    };

    expect_decode_refusal();
    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert!(snapshot.workspaces.is_empty());
    assert!(!snapshot.credential_delivered);

    let admitted = adapter.bootstrap_runtime(&handle, &request).await.unwrap();
    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert_eq!(snapshot.workspaces.len(), 1);
    expect_decode_refusal();
    assert_eq!(
        adapter.bootstrap_runtime(&handle, &request).await.unwrap(),
        admitted
    );
    assert_eq!(backend.snapshot(&handle).await.unwrap(), snapshot);
}

#[test]
fn workspace_lifecycle_replay_checks_both_rank_and_child_barrier() {
    let mut ledger = MutationLedger::default();
    let workspace = MutationScope::Workspace("workspace".into());
    let agent = MutationScope::Agent {
        workspace: "workspace".into(),
        slot: AgentSlot::new("agent"),
    };
    let mut execute = |scope, action, key: char, origin, fence| {
        ledger.execute(
            Admission {
                scope,
                action,
                rt_op_id: &key.to_string().repeat(64),
                authority_fence: fence,
                originating_fence: origin,
                receiver: None,
                parent_superseded: false,
            },
            key.to_string(),
            &mut (),
            |_| Ok(()),
            |_, _| Ok(()),
            |_| Ok(()),
        )
    };
    execute(workspace.clone(), "initialize_workspace", 'a', 1, 1).unwrap();
    execute(agent.clone(), "install_skill", 'b', 1, 1).unwrap();
    execute(workspace.clone(), "remove_workspace", 'c', 2, 2).unwrap();
    assert!(execute(workspace.clone(), "initialize_workspace", 'a', 1, 4).is_err());
    execute(workspace.clone(), "initialize_workspace", 'd', 3, 3).unwrap();
    assert!(execute(workspace, "remove_workspace", 'c', 2, 4).is_err());
    assert!(execute(agent.clone(), "install_skill", 'b', 1, 2).is_err());
    execute(agent, "install_skill", 'e', 2, 2).unwrap();
}

#[test]
fn evicted_receipts_cannot_execute_again_at_a_higher_authority() {
    let mut ledger = MutationLedger::default();
    for origin in 1..=257_u64 {
        let effect = ledger.execute(
            Admission {
                scope: MutationScope::Runtime,
                action: "test",
                rt_op_id: &format!("{origin:064x}"),
                authority_fence: origin,
                originating_fence: origin,
                receiver: None,
                parent_superseded: false,
            },
            origin.to_string(),
            &mut (),
            |_| Ok(()),
            |_, _| Ok(()),
            |_| Ok(origin),
        );
        assert_eq!(effect, Ok(FencedReceipt::new(origin, origin)));
    }

    let replay = |ledger: &mut MutationLedger, origin: u64| {
        ledger.execute(
            Admission {
                scope: MutationScope::Runtime,
                action: "test",
                rt_op_id: &format!("{origin:064x}"),
                authority_fence: 258,
                originating_fence: origin,
                receiver: None,
                parent_superseded: false,
            },
            origin.to_string(),
            &mut (),
            |_| Ok(()),
            |_, _| Ok(()),
            |_| -> crate::Result<u64> { panic!("replay must never run the effect") },
        )
    };
    assert_eq!(ledger.receipts.len(), RECEIPTS_PER_SCOPE);
    assert!(matches!(
        replay(&mut ledger, 1),
        Err(AdapterError::Rejected(_))
    ));
    assert_eq!(replay(&mut ledger, 2), Ok(FencedReceipt::new(258, 2)));
}
