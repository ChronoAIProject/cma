//! Conservative overlap detection; uncertainty retains the original serial path.
use std::collections::BTreeSet;

use layer2_core::sandbox::Sandbox;
use layer3_adapter::{agent_sandbox::NativePoolClaim, RuntimeHandle, RuntimeObservation};

type Aliases = BTreeSet<(&'static str, String)>;

pub(in crate::sandbox::reconciliation) fn independent<'a>(
    sandboxes: impl Iterator<Item = &'a Sandbox>,
    inventory: &[RuntimeObservation],
) -> Result<Vec<RuntimeHandle>, &'static str> {
    let mut seen = Aliases::new();
    let mut handles = Vec::new();
    for sandbox in sandboxes {
        let mut owned = Aliases::new();
        let mut native = false;
        for binding in sandbox
            .runtime
            .iter()
            .chain(sandbox.lifecycle.suspended_runtime.as_deref())
        {
            let handle = RuntimeHandle::new(binding.runtime_id.clone());
            add(&mut owned, "runtime", handle.as_str())?;
            if let Some((name, uid)) = handle
                .native_member_identity()
                .map_err(|_| "ambiguous_targets")?
            {
                native = true;
                add(&mut owned, "native_member", name)?;
                add(&mut owned, "native_member_uid", uid)?;
            }
            let mut observations = inventory.iter().filter(|row| row.handle == handle);
            if let Some(row) = observations.next() {
                if observations.next().is_some()
                    || row.sandbox_id != sandbox.id.as_str()
                    || binding
                        .provision_generation
                        .is_some_and(|generation| generation != row.generation)
                {
                    return Err("ambiguous_targets");
                }
            }
            handles.push(handle);
        }
        if let Some(home) = &sandbox.lifecycle.home {
            add(&mut owned, "home_volume", &home.request.volume_id)?;
            if let Some(receipt) = &home.receipt {
                // Scope is deliberately not used to distinguish aliases: a false
                // collision loses overlap but cannot authorize concurrent mutation.
                add(&mut owned, "home_storage", &receipt.storage_reference)?;
                add(&mut owned, "home_storage_uid", &receipt.storage_generation)?;
                if let Some(origin) = &receipt.native_authority {
                    claim(&mut owned, &origin.claim)?;
                    add(&mut owned, "native_member_uid", &origin.sandbox_uid)?;
                    add(&mut owned, "home_storage_uid", &origin.pvc_uid)?;
                }
            } else if native {
                return Err("ambiguous_targets");
            }
            if let Some(pool) = &home.native_pool {
                // Transitional cleanup can retain additional provider aliases.
                // Preserve its previous ordering instead of interpreting them here.
                if pool.cleanup.is_some() {
                    return Err("ambiguous_targets");
                }
                if let Some(assigned) = &pool.claim {
                    claim(&mut owned, assigned)?;
                } else {
                    return Err("ambiguous_targets");
                }
            }
        } else if native {
            return Err("ambiguous_targets");
        }
        // Repeated references inside one validated Sandbox are normal. Only
        // another Sandbox's reference forces whole-initialization serialization.
        if owned.iter().any(|alias| seen.contains(alias)) {
            return Err("overlapping_targets");
        }
        seen.extend(owned);
    }
    Ok(handles)
}

fn add(aliases: &mut Aliases, kind: &'static str, value: &str) -> Result<(), &'static str> {
    if value.is_empty() || value.len() > 8_192 || value.chars().any(char::is_control) {
        return Err("ambiguous_targets");
    }
    aliases.insert((kind, value.to_owned()));
    Ok(())
}

fn claim(aliases: &mut Aliases, claim: &NativePoolClaim) -> Result<(), &'static str> {
    add(aliases, "native_claim", &claim.name)?;
    add(aliases, "native_claim_uid", &claim.uid)?;
    add(
        aliases,
        "native_member",
        claim.sandbox_name.as_deref().ok_or("ambiguous_targets")?,
    )
}

#[cfg(test)]
pub(super) mod mongo_fixture {
    use super::inventory_fixture::{policy, Homes, InventoryFailure};
    use crate::sandbox::reconciliation::{
        binding_holds::BindingResources,
        homes::{HomeInventory, HomeInventoryStep, OrphanLease, OrphanLeaseCheck},
        SandboxReconciler,
    };
    use crate::store::{
        agent_ownership::MongoAgentOwnership,
        sandbox_maintenance::mongo_integration_tests::{database, fixture},
        MongoSandboxStore,
    };
    use layer2_core::{
        agent_ownership::{Member, OwnershipStore, WorkScope, PROTOCOL_VERSION},
        sandbox::{
            store::{SandboxReconciliationStore, SandboxStore},
            SandboxHome, SandboxPolicy, SandboxStoreError,
        },
    };
    use layer3_adapter::{
        codex::{CodexAdapter, CodexSandboxSpec},
        RoutedHomeVolumes,
    };
    use mongodb::bson::{doc, DateTime, Document};
    use std::sync::Arc;
    struct HomeAuthority {
        members: MongoAgentOwnership,
        store: MongoSandboxStore,
    }

    #[async_trait::async_trait]
    impl OrphanLeaseCheck for HomeAuthority {
        async fn is_current(&self, lease: &OrphanLease) -> Result<bool, SandboxStoreError> {
            let membership = self.members.membership().await.map_err(unavailable)?;
            let leader = membership
                .members
                .iter()
                .filter(|member| member.is_live(membership.now_ms) && !member.draining)
                .map(|member| member.instance_id.as_str())
                .min();
            if leader != Some(lease.member_instance_id.as_str()) {
                return Ok(false);
            }
            self.store
                .confirm_global_reconciliation(
                    "fixture",
                    &work_scope(&lease.member_instance_id, lease.placement_revision),
                    lease.fence,
                )
                .await
        }
    }

    fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
        SandboxStoreError::Unavailable(error.to_string())
    }

    enum HomeCase {
        MultiRoute,
        Held,
        LeaderChange,
    }

    async fn run_homes(case: HomeCase) {
        let (client, name, store) = database().await;
        let db = client.database(&name);
        let members = MongoAgentOwnership::open(&client, &name).await.unwrap();
        for instance_id in ["first-manager", "second-manager"] {
            members
                .register(Member {
                    instance_id: instance_id.into(),
                    protocol: PROTOCOL_VERSION,
                    relay_address: "http://fixture.invalid".into(),
                    expires_at_ms: 0,
                    draining: false,
                    owned_agents: 0,
                    max_owned_agents: 16,
                })
                .await
                .unwrap();
        }
        let authority = HomeAuthority {
            members,
            store: store.clone(),
        };
        let leader = claim(&authority.store, "first-manager", 1).await;
        let local = Homes::new("local", 2);
        let native = Homes::new("native", 1);
        let routes = RoutedHomeVolumes::new(
            Some((Arc::new(local.clone()), policy())),
            Some((Arc::new(native.clone()), policy())),
        )
        .unwrap();
        let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let reconciler = SandboxReconciler::new(
            Arc::new(store.clone()),
            Arc::new(adapter.with_home_volumes(Arc::new(routes))),
            Arc::new(SandboxPolicy::default()),
            "fixture".into(),
        );
        let mut inventory = HomeInventory::new(leader.clone(), BindingResources::default());
        match case {
            HomeCase::MultiRoute => {
                *native.failure.lock().unwrap() = Some((0, InventoryFailure::Corrupt));
                let mut failed = false;
                for _ in 0..12 {
                    match inventory.advance(&reconciler, &authority).await {
                        Ok(HomeInventoryStep::Yielded) => {}
                        Err(SandboxStoreError::Unavailable(_)) => {
                            failed = true;
                            break;
                        }
                        result => {
                            panic!("expected an incomplete provider inventory, got {result:?}")
                        }
                    }
                }
                assert!(failed);
                assert_eq!(*local.calls.lock().unwrap(), [0, 1]);
                assert!(local.removed.lock().unwrap().is_empty());
                finish(&mut inventory, &reconciler, &authority).await;
                assert_eq!(*local.calls.lock().unwrap(), [0, 1]);
                assert_eq!(*native.calls.lock().unwrap(), [0, 0]);
                assert_eq!(local.removed.lock().unwrap().len(), 2);
                assert_eq!(native.removed.lock().unwrap().len(), 1);
            }
            HomeCase::Held => {
                let home = &local.rows[0];
                let (mut sandbox, _) = fixture(&store, &home.request.sandbox_id).await;
                sandbox.lifecycle.home = Some(Box::new(SandboxHome {
                    request: home.request.clone(),
                    receipt: Some(home.receipt.clone()),
                    released: false,
                    native_pool: None,
                }));
                sandbox.revision += 1;
                store
                    .save_sandbox(sandbox.revision - 1, sandbox.clone())
                    .await
                    .unwrap();
                reconciler
                    .binding_holds
                    .begin(&sandbox, &[])
                    .unwrap()
                    .raced();
                let durable = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
                inventory = HomeInventory::new(
                    leader,
                    BindingResources::from_global_authority([&durable], &[]),
                );
                finish(&mut inventory, &reconciler, &authority).await;
                assert_eq!(
                    *local.removed.lock().unwrap(),
                    [local.rows[1].request.volume_id.clone()]
                );
                assert_eq!(native.removed.lock().unwrap().len(), 1);
                assert!(reconciler.binding_holds.contains(sandbox.id.as_str()));
                assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
            }
            HomeCase::LeaderChange => {
                let mut nonleader = HomeInventory::new(
                    OrphanLease {
                        member_instance_id: "second-manager".into(),
                        ..leader.clone()
                    },
                    BindingResources::default(),
                );
                assert_eq!(
                    nonleader.advance(&reconciler, &authority).await.unwrap(),
                    HomeInventoryStep::AuthorityLost
                );
                assert!(local.calls.lock().unwrap().is_empty());
                for _ in 0..2 {
                    assert_eq!(
                        inventory.advance(&reconciler, &authority).await.unwrap(),
                        HomeInventoryStep::Yielded
                    );
                }
                authority
                    .members
                    .heartbeat("first-manager", true)
                    .await
                    .unwrap();
                let lease = db.collection::<Document>("native_cold_pool_retirements");
                assert_eq!(lease.update_one(
                    doc! { "_id": { "deployment": "fixture", "orphan_reconciliation": true } },
                    doc! { "$set": { "lease_until": DateTime::from_millis(0) } },
                ).await.unwrap().matched_count, 1);
                let successor = claim(&authority.store, "second-manager", 2).await;
                assert!(successor.fence > leader.fence);
                assert_eq!(
                    inventory.advance(&reconciler, &authority).await.unwrap(),
                    HomeInventoryStep::AuthorityLost
                );
                assert!(local.removed.lock().unwrap().is_empty());
                finish(
                    &mut HomeInventory::new(successor, BindingResources::default()),
                    &reconciler,
                    &authority,
                )
                .await;
                assert_eq!(*local.calls.lock().unwrap(), [0, 0, 1]);
                assert_eq!(local.removed.lock().unwrap().len(), 2);
                assert_eq!(native.removed.lock().unwrap().len(), 1);
            }
        }
        db.drop().await.unwrap();
    }
    fn work_scope(member: &str, placement_revision: u64) -> WorkScope<'_> {
        WorkScope {
            member_instance_id: member,
            protocol: PROTOCOL_VERSION,
            buckets: &[0],
            placement_revision,
        }
    }
    async fn claim(
        store: &MongoSandboxStore,
        member: &str,
        placement_revision: u64,
    ) -> OrphanLease {
        let fence = store
            .claim_global_reconciliation("fixture", &work_scope(member, placement_revision))
            .await
            .unwrap()
            .unwrap();
        OrphanLease {
            member_instance_id: member.into(),
            placement_revision,
            fence,
        }
    }
    async fn finish(
        inventory: &mut HomeInventory,
        reconciler: &SandboxReconciler,
        authority: &HomeAuthority,
    ) {
        for _ in 0..24 {
            if inventory.advance(reconciler, authority).await.unwrap()
                == HomeInventoryStep::Complete
            {
                return;
            }
        }
        panic!("complete provider inventory did not settle in the expected number of steps");
    }
    pub(in crate::sandbox::reconciliation::startup) async fn multi_route_inventory() {
        run_homes(HomeCase::MultiRoute).await;
    }

    pub(in crate::sandbox::reconciliation::startup) async fn held_home_inventory() {
        run_homes(HomeCase::Held).await;
    }

    pub(in crate::sandbox::reconciliation::startup) async fn leader_change_inventory() {
        run_homes(HomeCase::LeaderChange).await;
    }
}

#[cfg(test)]
pub(in crate::sandbox::reconciliation) mod inventory_fixture {
    use layer3_adapter::{
        HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
        HomeVolumeScope, HomeVolumeStore, InventoryCursor,
    };
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[derive(Clone, Copy)]
    pub(crate) enum InventoryFailure {
        Deadline,
        Corrupt,
    }

    #[derive(Clone)]
    pub(crate) struct Homes {
        scope: HomeVolumeScope,
        pub(crate) rows: Vec<HomeVolumeAttachment>,
        pub(crate) calls: Arc<Mutex<Vec<usize>>>,
        pub(crate) removed: Arc<Mutex<Vec<String>>>,
        pub(crate) failure: Arc<Mutex<Option<(usize, InventoryFailure)>>>,
    }

    impl Homes {
        pub(crate) fn new(route: &str, count: usize) -> Self {
            let scope = HomeVolumeScope::from_authority("kubernetes-pvc-v1", &[route]).unwrap();
            let rows = (0..count)
                .map(|i| {
                    let request = HomeVolumeRequest {
                        scope: Some(scope.clone()),
                        volume_id: format!("home-{route}-{i}"),
                        sandbox_id: format!("sbx_{route}_{i}"),
                        policy: policy(),
                    };
                    let receipt = HomeVolumeReceipt {
                        native_authority: None,
                        volume_id: request.volume_id.clone(),
                        request_sha256: request.computed_sha256(),
                        storage_reference: format!("pvc-{route}-{i}"),
                        storage_generation: format!("uid-{route}-{i}"),
                    };
                    HomeVolumeAttachment { request, receipt }
                })
                .collect();
            Self {
                scope,
                rows,
                calls: Default::default(),
                removed: Default::default(),
                failure: Default::default(),
            }
        }
    }

    pub(crate) fn policy() -> HomeVolumePolicy {
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "disk".into(),
            capacity_gib: 1,
            template_name: "seed".into(),
            template_generation: "seed-uid".into(),
        }
    }

    struct Cursor {
        homes: Homes,
        index: usize,
        items: Vec<HomeVolumeAttachment>,
    }

    #[async_trait::async_trait]
    impl InventoryCursor<HomeVolumeAttachment> for Cursor {
        async fn advance(&mut self) -> layer3_adapter::Result<Option<Vec<HomeVolumeAttachment>>> {
            if self.index == self.homes.rows.len() {
                return Ok(Some(std::mem::take(&mut self.items)));
            }
            self.homes.calls.lock().unwrap().push(self.index);
            let failure = {
                let mut failure = self.homes.failure.lock().unwrap();
                if failure.is_some_and(|(index, _)| index == self.index) {
                    failure.take()
                } else {
                    None
                }
            };
            match failure.map(|(_, failure)| failure) {
                Some(InventoryFailure::Deadline) => std::future::pending::<()>().await,
                Some(_) => {
                    return Err(layer3_adapter::AdapterError::Rejected(
                        "invalid inventory fixture".into(),
                    ))
                }
                None => tokio::time::sleep(Duration::from_secs(2)).await,
            }
            self.items.push(self.homes.rows[self.index].clone());
            self.index += 1;
            Ok(None)
        }
    }

    #[async_trait::async_trait]
    impl HomeVolumeStore for Homes {
        fn allocation_scope(&self) -> Option<HomeVolumeScope> {
            Some(self.scope.clone())
        }
        fn inventory_cursor(&self) -> Option<Box<dyn InventoryCursor<HomeVolumeAttachment>>> {
            Some(Box::new(Cursor {
                homes: self.clone(),
                index: 0,
                items: vec![],
            }))
        }
        async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
            panic!("bounded maintenance must use the incremental provider path")
        }
        async fn prepare(
            &self,
            _: &HomeVolumeRequest,
        ) -> layer3_adapter::Result<HomeVolumeReceipt> {
            unreachable!()
        }
        async fn verify(&self, attachment: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
            assert!(self.rows.contains(attachment));
            Ok(())
        }
        async fn remove(
            &self,
            request: &HomeVolumeRequest,
            _: Option<&HomeVolumeReceipt>,
        ) -> layer3_adapter::Result<()> {
            self.removed.lock().unwrap().push(request.volume_id.clone());
            Ok(())
        }
    }
}
