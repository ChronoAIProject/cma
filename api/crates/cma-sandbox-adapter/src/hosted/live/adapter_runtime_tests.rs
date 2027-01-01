use super::*;

fn state(generation: u64) -> RuntimeState {
    RuntimeState {
        own_credential: false,
        home_directory: "/home/cma".into(),
        provision: ProviderIdentity {
            sandbox_id: "sandbox".into(),
            generation,
            image_sha256: "a".repeat(43),
            spec_fingerprint: "b".repeat(43),
            runtime_contract: crate::RUNTIME_CONTRACT_VERSION.into(),
        },
        home_volume: None,
    }
}

#[test]
fn cache_replacement_requires_same_sandbox_and_strictly_newer_generation() {
    let current = state(1);
    assert!(supersedes(&current, &state(2)));
    assert!(!supersedes(&current, &state(1)));
    assert!(!supersedes(&state(2), &state(1)));

    let mut foreign = state(2);
    foreign.provision.sandbox_id = "another-sandbox".into();
    assert!(!supersedes(&current, &foreign));

    let mut changed_home = state(2);
    changed_home.home_directory = "/home/other".into();
    assert!(!supersedes(&current, &changed_home));
}

#[tokio::test]
async fn runtime_cache_keeps_exact_owner_and_admits_only_adopted_successor() {
    use crate::codex::{CodexAdapter, CodexSandboxSpec};
    let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let adapter = adapter.hosted();
    let handle = RuntimeHandle::new("same-runtime");
    let home = super::adopted_state_tests::home_fixture();
    let mut original = state(7);
    original.home_volume = Some(Box::new(home.clone()));
    let mut spec = SandboxSpec {
        sandbox_id: original.provision.sandbox_id.clone(),
        home_directory: original.home_directory.clone(),
        own_credential: original.own_credential,
        home_volume: Some(Box::new(home)),
        ..Default::default()
    };
    assert_eq!(
        adapter
            .attach_state(handle.clone(), &spec, original.provision.clone())
            .await,
        Ok(handle.clone())
    );
    assert_eq!(adapter.known_state(&handle).await.unwrap(), original);
    assert_eq!(
        adapter
            .attach_adopted_state(handle.clone(), &spec, original.provision.clone())
            .await,
        Ok(handle.clone())
    );

    let adopted_handle = RuntimeHandle::new("adopted-runtime");
    assert_eq!(
        adapter
            .attach_adopted_state(adopted_handle.clone(), &spec, original.provision.clone())
            .await,
        Ok(adopted_handle.clone())
    );
    assert_eq!(
        adapter.known_state(&adopted_handle).await.unwrap(),
        original
    );

    let mut newer = original.provision.clone();
    newer.generation = 8;
    let reused = Err(AdapterError::Rejected(
        "provider reused live runtime handle same-runtime".into(),
    ));
    assert_eq!(
        adapter
            .attach_state(handle.clone(), &spec, newer.clone())
            .await,
        reused
    );
    assert_eq!(adapter.known_state(&handle).await.unwrap(), original);
    let mut foreign = newer.clone();
    foreign.sandbox_id = "foreign".into();
    assert_eq!(
        adapter
            .attach_adopted_state(handle.clone(), &spec, foreign)
            .await,
        reused
    );
    spec.home_volume
        .as_mut()
        .unwrap()
        .receipt
        .storage_generation
        .push_str("-other");
    assert_eq!(
        adapter
            .attach_adopted_state(handle.clone(), &spec, newer.clone())
            .await,
        reused
    );
    assert_eq!(adapter.known_state(&handle).await.unwrap(), original);
    spec.home_volume = original.home_volume.clone();
    assert_eq!(
        adapter
            .attach_adopted_state(handle.clone(), &spec, newer.clone())
            .await,
        Ok(handle.clone())
    );
    let mut expected = original.clone();
    expected.provision = newer;
    assert_eq!(adapter.known_state(&handle).await.unwrap(), expected);
    assert_eq!(
        adapter
            .attach_adopted_state(handle.clone(), &spec, original.provision)
            .await,
        reused
    );
    assert_eq!(adapter.known_state(&handle).await.unwrap(), expected);
    assert!(backend.requests().await.is_empty());
}
