use super::super::tests::Runtime;
use super::*;
use layer3_adapter::{
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, RuntimeHandle,
    RuntimeObservation,
};
use std::sync::atomic::Ordering::SeqCst;

fn attachment(sandbox: &str, volume: &str, mode: HomeVolumeMode) -> HomeVolumeAttachment {
    HomeVolumeAttachment {
        request: HomeVolumeRequest {
            volume_id: volume.into(),
            sandbox_id: sandbox.into(),
            policy: HomeVolumePolicy {
                mode,
                storage_class: "fixture-storage".into(),
                capacity_gib: 1,
                template_name: String::new(),
                template_generation: String::new(),
            },
            scope: None,
        },
        receipt: HomeVolumeReceipt {
            native_authority: None,
            volume_id: volume.into(),
            request_sha256: "fixture-digest".into(),
            storage_reference: format!("storage-{volume}"),
            storage_generation: "generation-1".into(),
        },
    }
}

fn runtime(sandbox: &str, generation: u64) -> RuntimeObservation {
    RuntimeObservation {
        sandbox_id: sandbox.into(),
        generation,
        handle: RuntimeHandle(format!("fixture-{sandbox}-{generation}")),
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: Default::default(),
    }
}

#[tokio::test]
async fn physical_inventory_reads_runtimes_before_homes() {
    let adapter = Runtime::default();
    adapter.no_home_authority.store(true, SeqCst);
    adapter.listed.lock().unwrap().extend([
        runtime("sbx_foreign", 3),
        runtime("sbx_first", 4),
        runtime("sbx_first", 9),
    ]);
    adapter.live.lock().unwrap().insert("sbx_second".into());
    let scope = BTreeSet::from(["sbx_first".into(), "sbx_second".into()]);
    let observed = observe_physical(&adapter, false, &scope, &[], &BTreeSet::new())
        .await
        .unwrap();
    assert_eq!(
        observed.present,
        [
            "runtime:sbx_first:4",
            "runtime:sbx_first:9",
            "runtime:sbx_second",
        ],
    );
    assert_eq!(
        *adapter.exact_runtime_reads.lock().unwrap(),
        ["sbx_first", "sbx_second"],
    );
    assert!(observed.unproven.is_empty());
    assert_eq!(adapter.homes.inventory_reads.load(SeqCst), 0);

    adapter.listed.lock().unwrap().clear();
    adapter.live.lock().unwrap().clear();
    assert!(matches!(
        observe_physical(&adapter, false, &scope, &[], &BTreeSet::new()).await,
        Err(error) if error == unavailable()
    ));
}

#[tokio::test]
async fn physical_inventory_retains_every_applicable_home() {
    let adapter = Runtime::default();
    let legacy = HomeVolumeMode::LegacySnapshot;
    adapter.homes.live.lock().unwrap().extend([
        attachment("sbx_foreign", "unrelated", legacy),
        attachment("sbx_owned", "found-by-sandbox", legacy),
        attachment("sbx_foreign", "found-by-volume", legacy),
        attachment("sbx_owned", "found-last", legacy),
    ]);
    let exact = attachment("sbx_owned", "native", HomeVolumeMode::NativeVctFullHomeV2);
    let scope = BTreeSet::from(["sbx_owned".into()]);
    let known = BTreeSet::from(["found-by-volume".into()]);
    let observed = observe_physical(&adapter, false, &scope, &[exact], &known)
        .await
        .unwrap();
    assert_eq!(
        observed.present,
        ["found-by-sandbox", "found-by-volume", "found-last"],
    );
    assert!(observed.unproven.is_empty());
    assert_eq!(adapter.homes.inventory_reads.load(SeqCst), 1);
    assert!(adapter.homes.exact_reads.lock().unwrap().is_empty());
}

#[tokio::test]
async fn physical_inventory_uses_the_configured_mode() {
    assert!(!native_inventory_enabled(None));
    assert!(!native_inventory_enabled(Some(false)));
    assert!(native_inventory_enabled(Some(true)));

    let adapter = Runtime::default();
    let scope = BTreeSet::from(["sbx_first".into(), "sbx_second".into()]);
    let legacy = attachment("sbx_first", "legacy", HomeVolumeMode::LegacySnapshot);
    let present = attachment("sbx_first", "present", HomeVolumeMode::NativeVctEmptyV1);
    let absent = attachment("sbx_second", "absent", HomeVolumeMode::NativeVctFullHomeV2);
    let retained = [absent.clone(), legacy, present.clone()];
    adapter.homes.live.lock().unwrap().push(present.clone());

    adapter.native.lock().unwrap().push("pod:sbx_second".into());
    let blocked = observe_physical(&adapter, true, &scope, &retained, &BTreeSet::new())
        .await
        .unwrap();
    assert_eq!(blocked.present, ["pod:sbx_second"]);
    assert!(blocked.unproven.is_empty());
    assert!(adapter.homes.exact_reads.lock().unwrap().is_empty());

    adapter.native.lock().unwrap().clear();
    let exact = observe_physical(&adapter, true, &scope, &retained, &BTreeSet::new())
        .await
        .unwrap();
    assert!(exact.present.is_empty());
    assert_eq!(exact.unproven, ["legacy", "present"]);
    assert_eq!(
        *adapter.homes.exact_reads.lock().unwrap(),
        [absent, present]
    );
    assert_eq!(adapter.homes.inventory_reads.load(SeqCst), 0);
    assert_eq!(adapter.runtime_inventory_reads.load(SeqCst), 0);
    assert!(adapter.exact_runtime_reads.lock().unwrap().is_empty());
    assert_eq!(
        *adapter.native_scopes.lock().unwrap(),
        [scope.clone(), scope.clone()]
    );

    adapter.native_down.store(true, SeqCst);
    assert!(read_native_census(&adapter, &BTreeSet::new())
        .await
        .unwrap()
        .is_empty());
    assert!(matches!(
        observe_physical(&adapter, true, &scope, &retained, &BTreeSet::new()).await,
        Err(error) if error == unavailable()
    ));
    assert_eq!(
        *adapter.native_scopes.lock().unwrap(),
        [scope.clone(), scope.clone(), scope]
    );

    let legacy_mode = Runtime::default();
    let checked = observe_physical(
        &legacy_mode,
        false,
        &BTreeSet::from(["sbx_first".into(), "sbx_second".into()]),
        &retained,
        &BTreeSet::new(),
    )
    .await
    .unwrap();
    assert!(checked.present.is_empty() && checked.unproven.is_empty());
    assert_eq!(
        *legacy_mode.homes.exact_reads.lock().unwrap(),
        [retained[0].clone(), retained[2].clone()],
    );
    assert_eq!(legacy_mode.homes.inventory_reads.load(SeqCst), 1);
    assert!(legacy_mode.native_scopes.lock().unwrap().is_empty());
}
