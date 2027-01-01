use super::retained_decisions::sandbox;
use cma_core_store::create_rollback::cold_receiver::{
    cold_create_receiver_from_row, create_receiver_from_row, rollback_create_from_row,
    CreateReceiverRecords, ALLOCATION_DISPATCH,
};
use cma_core_store::create_rollback::create_allocation_dispatch::{
    cold_allocation_dispatch, journaled_cold_allocation_dispatch,
};
use cma_core_store::create_rollback::home_dispatch::{
    cold_home_dispatch, home_dispatch_matches, single_home_dispatch, HOME_DISPATCH,
};
use cma_core_store::create_rollback::terminal_receipt::DETACHED_AUTHORITY;
use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxHome, SandboxNativePool, SandboxStoreError,
};
use layer3_adapter::agent_sandbox::*;
use layer3_adapter::{
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope, RuntimeImage,
    RUNTIME_CONTRACT_LABEL,
};
use mongodb::bson::{deserialize_from_document, doc, serialize_to_document, Bson, Document};

const GENERATION: u64 = 7;

struct Records;

impl CreateReceiverRecords for Records {
    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
        deserialize_from_document(row.get_document("record").unwrap().clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }
}

pub(super) fn context(phase: OpExecPhase) -> OperationContext {
    let id = sandbox().id;
    let mut context = OperationContext {
        resource: OperationResource::Sandbox,
        lease: deserialize_from_document(doc! {
            "op_id": "create", "op_kind": "provision_sandbox", "op_fence": 8_i64,
            "admitted_fence": 6_i64, "owner_member": "member", "lease_until_ms": 100_i64,
            "deadline_at_ms": 200_i64, "phase": "executing",
        })
        .unwrap(),
        owner_epoch: 9,
        runtime_generation: GENERATION,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: format!("sbx-{}", id.as_str()),
            claim: None,
            controller: None,
        },
        sandbox_id: id,
    };
    context.lease.phase = phase;
    context
}

pub(super) fn native_home(id: &layer2_core::SandboxId) -> SandboxHome {
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "standard-rwo".into(),
        capacity_gib: 8,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let mut home = SandboxHome::reserve(id, policy.clone()).unwrap();
    // Two fixtures of one Sandbox name the same Home.
    home.request.volume_id = "home_fixture".into();
    home.request.scope = Some(
        HomeVolumeScope::from_authority(
            "native-vct-empty-v1",
            &["attachment-test", "default", "runtime"],
        )
        .unwrap(),
    );
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: RuntimeImage {
                    uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                    labels: std::collections::BTreeMap::from([
                        (RUNTIME_CONTRACT_LABEL.into(), "4".into()),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]),
                },
                cpu_millis: 1000,
                memory_mib: 2048,
                home: policy,
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "pool".into(),
            uid: "pool-uid".into(),
            template_name: "template".into(),
            template_uid: "template-uid".into(),
            config_sha256: "a".repeat(64),
        },
        home: home.request.clone(),
        runtime_generation: 7,
    };
    let claim = NativePoolClaim {
        request: request.clone(),
        name: "claim".into(),
        uid: "claim-uid".into(),
        resource_version: "1".into(),
        sandbox_name: Some("member".into()),
    };
    home.native_pool = Some(Box::new(SandboxNativePool {
        request,
        claim: Some(claim.clone()),
        cleanup: None,
        cleaned: false,
    }));
    home.bind(HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin {
            claim,
            sandbox_uid: "sandbox-uid".into(),
            pvc_uid: "pvc-uid".into(),
        })),
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-member".into(),
        storage_generation: "pvc-uid".into(),
    })
    .unwrap();
    home
}

fn bound() -> Sandbox {
    let mut parent = sandbox();
    parent.lifecycle.home = Some(Box::new(native_home(&parent.id)));
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "agent-sandbox:member:sandbox-uid".into(),
        runtime_version: "image".into(),
        provision_generation: Some(GENERATION),
        boot_id: Some("a".repeat(32)),
        bound_at: "2026-12-31T00:00:00Z".into(),
    });
    parent
}

fn row(parent: &Sandbox, detached: bool) -> Document {
    let marker = journaled_cold_allocation_dispatch(&context(OpExecPhase::Executing)).unwrap();
    let mut row = doc! {
        "record": serialize_to_document(parent).unwrap(),
        ALLOCATION_DISPATCH: marker,
    };
    if detached {
        row.insert(DETACHED_AUTHORITY, doc! {});
    }
    row
}

fn home(parent: &mut Sandbox) -> &mut SandboxHome {
    parent.lifecycle.home.as_deref_mut().unwrap()
}

fn pool(parent: &mut Sandbox) -> &mut SandboxNativePool {
    home(parent).native_pool.as_deref_mut().unwrap()
}

/// What an attached and a detached row answer: the receiver, nothing, or a contradiction.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Receiver,
    Nothing,
    Contradiction,
}

fn answer(ctx: &OperationContext, row: &Document) -> Answer {
    match cold_create_receiver_from_row::<Records>(ctx, row) {
        Ok(Some(_)) => Answer::Receiver,
        Ok(None) => Answer::Nothing,
        Err(SandboxStoreError::Corrupt(message)) => {
            assert_eq!(
                message,
                "detached Create receiver authority disagrees with its allocation"
            );
            Answer::Contradiction
        }
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn a_receiver_needs_the_exact_marker_and_authority() {
    use Answer::{Contradiction, Nothing, Receiver};
    let ctx = context(OpExecPhase::Executing);
    type Change = fn(&mut Sandbox);
    let changes: [(&str, Change, Answer, Answer); 16] = [
        ("unchanged", |_| {}, Receiver, Receiver),
        ("no home", |p| p.lifecycle.home = None, Nothing, Nothing),
        (
            "released home",
            |p| home(p).released = true,
            Nothing,
            Nothing,
        ),
        ("no receipt", |p| home(p).receipt = None, Nothing, Nothing),
        ("no runtime", |p| p.runtime = None, Nothing, Nothing),
        (
            "no origin",
            |p| home(p).receipt.as_mut().unwrap().native_authority = None,
            Nothing,
            Contradiction,
        ),
        (
            "another generation",
            |p| p.runtime.as_mut().unwrap().provision_generation = Some(GENERATION + 1),
            Nothing,
            Contradiction,
        ),
        (
            "invalid boot",
            |p| p.runtime.as_mut().unwrap().boot_id = Some("A".repeat(32)),
            Nothing,
            Contradiction,
        ),
        (
            "invalid home",
            |p| home(p).request.sandbox_id = "sbx_other".into(),
            Nothing,
            Contradiction,
        ),
        (
            "unstarted runtime",
            |p| p.runtime.as_mut().unwrap().boot_id = None,
            Receiver,
            Receiver,
        ),
        (
            "short boot",
            |p| p.runtime.as_mut().unwrap().boot_id = Some("a".repeat(31)),
            Nothing,
            Contradiction,
        ),
        (
            "another claim request",
            |p| {
                let pool = pool(p);
                pool.request.pool.uid = "other".into();
                pool.claim.as_mut().unwrap().request.pool.uid = "other".into();
            },
            Nothing,
            Receiver,
        ),
        ("no pool", |p| home(p).native_pool = None, Nothing, Receiver),
        (
            "cleaned pool",
            |p| pool(p).cleaned = true,
            Nothing,
            Contradiction,
        ),
        (
            "another claim uid",
            |p| pool(p).claim.as_mut().unwrap().uid = "other".into(),
            Nothing,
            Receiver,
        ),
        (
            "another claim name",
            |p| pool(p).claim.as_mut().unwrap().name = "other".into(),
            Nothing,
            Receiver,
        ),
    ];
    for (name, change, attached, detached) in changes {
        let mut parent = bound();
        change(&mut parent);
        assert_eq!(answer(&ctx, &row(&parent, false)), attached, "{name}");
        assert_eq!(answer(&ctx, &row(&parent, true)), detached, "{name}");
    }
    // The marker is compared before the row is decoded.
    let plain = cold_allocation_dispatch(&ctx).unwrap();
    for (marker, attached, detached) in [
        (Some(Bson::Document(plain)), Receiver, Receiver),
        (
            Some(Bson::Document(doc! {"op_id": "create"})),
            Nothing,
            Contradiction,
        ),
        (Some(Bson::String("marker".into())), Nothing, Contradiction),
        (None, Nothing, Contradiction),
    ] {
        for (is_detached, expected) in [(false, attached), (true, detached)] {
            let mut row = row(&bound(), is_detached);
            row.remove(ALLOCATION_DISPATCH);
            if let Some(marker) = &marker {
                row.insert(ALLOCATION_DISPATCH, marker.clone());
            }
            if expected != Receiver {
                row.insert("record", doc! {});
            }
            assert_eq!(answer(&ctx, &row), expected, "{marker:?}");
        }
    }
    let mut other = ctx;
    other.lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
    assert_eq!(answer(&other, &row(&bound(), true)), Nothing);
}

#[test]
fn a_rollback_reads_both_forms_of_its_home_marker() {
    let ctx = context(OpExecPhase::FencingRollback);
    let parent = bound();
    let request = &parent.lifecycle.home.as_deref().unwrap().request;
    let plain = cold_home_dispatch(&ctx, request).unwrap();
    assert_eq!(
        plain.get_str("request_digest").unwrap(),
        request.computed_sha256()
    );
    let single = single_home_dispatch(plain.clone());
    assert!(home_dispatch_matches(&plain, &plain) && home_dispatch_matches(&single, &plain));
    let mut foreign = request.clone();
    foreign.sandbox_id = "sbx_other".into();
    assert!(matches!(
        cold_home_dispatch(&ctx, &foreign),
        Err(SandboxStoreError::Conflict)
    ));
    let read = |marker: Option<Bson>, parent: &Sandbox| {
        let mut row = row(parent, false);
        if let Some(marker) = marker {
            row.insert(HOME_DISPATCH, marker);
        }
        rollback_create_from_row::<Records>(&ctx, &row).map(|(_, sent)| sent)
    };
    assert!(!read(None, &parent).unwrap());
    for marker in [plain.clone(), single] {
        assert!(read(Some(marker.into()), &parent).unwrap());
    }
    let mut unowned = bound();
    unowned.lifecycle.home = None;
    assert!(!read(None, &unowned).unwrap());
    for (marker, parent) in [
        (Bson::Document(doc! {"wrong": true}), &parent),
        (Bson::String("malformed".into()), &parent),
        (Bson::Null, &parent),
        (Bson::Document(plain), &unowned),
    ] {
        assert!(matches!(
            read(Some(marker), parent),
            Err(SandboxStoreError::Conflict)
        ));
    }
    // Only a rollback reads the Home marker.
    let mut row = row(&parent, false);
    row.insert(HOME_DISPATCH, "malformed");
    assert!(create_receiver_from_row::<Records>(&context(OpExecPhase::Executing), &row).is_ok());
    assert!(create_receiver_from_row::<Records>(&ctx, &row).is_err());
}
