use super::*;
use cma_runtime_wire::runtime::{RuntimeHandle, RuntimeImage};
use crate::{
    native_home_types::{NativePoolBinding, NativePoolPodPolicy, NativePoolSpec},
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest,
};

fn rollback() -> CreateAllocationRollback {
    let home = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctEmptyV1,
        storage_class: "fixture-storage".into(),
        capacity_gib: 2,
        template_name: "fixture-template".into(),
        template_generation: "fixture-generation".into(),
    };
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                generation: 1,
                image: RuntimeImage::default(),
                cpu_millis: 1000,
                memory_mib: 2048,
                home: home.clone(),
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "fixture-service".into(),
                image_pull_secrets: Vec::new(),
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "fixture-pool".into(),
            uid: "fixture-pool-uid".into(),
            template_name: "fixture-template".into(),
            template_uid: "fixture-template-uid".into(),
            config_sha256: "fixture-configuration".into(),
        },
        home: HomeVolumeRequest {
            volume_id: "fixture-volume".into(),
            sandbox_id: "fixture-sandbox".into(),
            policy: home,
            scope: None,
        },
        runtime_generation: 3,
    };
    CreateAllocationRollback {
        allocation: CreateAllocation {
            sandbox_id: "fixture-sandbox".into(),
            allocation_id: "fixture-allocation".into(),
            operation_id: "fixture-operation".into(),
            originating_fence: 11,
            runtime_generation: 3,
        },
        owner_member: "fixture-owner".into(),
        owner_epoch: 5,
        write_fence: 13,
        action_key: "fixture-action".into(),
        original_runtime: Some(RuntimeHandle::new("fixture-runtime")),
        native_claim: Some(Box::new(CreateAllocationClaim {
            recorded: Some(NativePoolClaim {
                request: request.clone(),
                name: "fixture-claim".into(),
                uid: "fixture-claim-uid".into(),
                resource_version: "17".into(),
                sandbox_name: Some("fixture-member".into()),
            }),
            request,
        })),
    }
}

#[test]
fn finality_matches_exact_rollback_identity() {
    let original = rollback();
    let finality = CreateAllocationFinality {
        rollback: original.clone(),
        controller: None,
        claim: None,
        claim_list_version: None,
        claim_compute_inventory: None,
        claim_cleanup: None,
        controller_list_version: "18".into(),
        pod_list_version: "19".into(),
    };
    assert!(finality.matches(&original));
    let changes: [fn(&mut CreateAllocationRollback); 17] = [
        |r| r.allocation.sandbox_id.push('!'),
        |r| r.allocation.allocation_id.push('!'),
        |r| r.allocation.operation_id.push('!'),
        |r| r.allocation.originating_fence += 1,
        |r| r.allocation.runtime_generation += 1,
        |r| r.owner_member.push('!'),
        |r| r.owner_epoch += 1,
        |r| r.write_fence += 1,
        |r| r.action_key.push('!'),
        |r| r.original_runtime = None,
        |r| r.original_runtime = Some(RuntimeHandle::new("")),
        |r| r.native_claim = None,
        |r| r.native_claim.as_mut().unwrap().recorded = None,
        |r| {
            r.native_claim
                .as_mut()
                .unwrap()
                .request
                .home
                .volume_id
                .push('!')
        },
        |r| {
            r.native_claim.as_mut().unwrap().request.pool.spec.home.mode =
                HomeVolumeMode::NativeVctFullHomeV2
        },
        |r| {
            r.native_claim
                .as_mut()
                .unwrap()
                .recorded
                .as_mut()
                .unwrap()
                .uid
                .push('!')
        },
        |r| {
            r.native_claim
                .as_mut()
                .unwrap()
                .recorded
                .as_mut()
                .unwrap()
                .request
                .runtime_generation += 1
        },
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut requested = original.clone();
        change(&mut requested);
        assert_ne!(original, requested, "fixture {index}");
        assert!(!finality.matches(&requested), "fixture {index}");
    }
}

struct Journal;

#[async_trait::async_trait]
impl AllocationDispatchJournal for Journal {
    async fn begin_post(&self, _: &AllocationPost) -> Result<AllocationSend> {
        panic!("scope observation must issue no POST")
    }

    async fn observe_post(&self, _: &AllocationPost, _: &AllocationObject) -> Result<()> {
        panic!("scope observation must record no POST")
    }

    async fn refuse_post(&self, _: &AllocationPost) -> Result<()> {
        panic!("scope observation must refuse no POST")
    }
}

#[tokio::test]
async fn dispatch_scope_is_visible_only_while_the_original_effect_runs() {
    assert!(!create_dispatch_active());
    let outer = rollback().allocation;
    let mut inner = outer.clone();
    inner.runtime_generation += 1;
    let journal: Arc<dyn AllocationDispatchJournal> = Arc::new(Journal);
    let result = with_allocation_dispatch(outer.clone(), journal.clone(), async {
        assert!(create_dispatch_active());
        assert!(!tokio::spawn(async { create_dispatch_active() })
            .await
            .unwrap());
        let observed = with_allocation_dispatch(inner.clone(), Arc::new(Journal), async {
            ALLOCATION_DISPATCH.with(|dispatch| {
                assert!(create_dispatch_active());
                dispatch
                    .allocation(&inner.sandbox_id, inner.runtime_generation)
                    .unwrap()
            })
        })
        .await;
        assert_eq!(observed, inner);
        assert_eq!(
            ALLOCATION_DISPATCH.with(|dispatch| {
                assert!(Arc::ptr_eq(&journal, &dispatch.journal));
                dispatch
                    .allocation(&outer.sandbox_id, outer.runtime_generation)
                    .unwrap()
            }),
            outer
        );
        23
    })
    .await;
    assert_eq!(result, 23);
    assert!(!create_dispatch_active());
}
