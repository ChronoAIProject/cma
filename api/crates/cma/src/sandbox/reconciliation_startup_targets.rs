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
    use crate::sandbox::reconciliation::{
        binding_holds::BindingResources,
        homes::{
            inventory_fixture::{policy, Homes, InventoryFailure},
            HomeInventory, HomeInventoryStep, OrphanLease, OrphanLeaseCheck,
        },
        SandboxReconciler,
    };
    use crate::store::{
        agent_ownership::MongoAgentOwnership,
        sandbox_maintenance::mongo_integration_tests::{database, fixture},
    };
    use layer2_core::{
        agent_ownership::{Member, OwnershipStore, PROTOCOL_VERSION},
        sandbox::{store::SandboxStore, SandboxHome, SandboxPolicy, SandboxStoreError},
    };
    use layer3_adapter::{
        codex::{CodexAdapter, CodexSandboxSpec},
        RoutedHomeVolumes,
    };
    use mongodb::bson::{doc, Document};
    use mongodb::{Collection, Database};
    use std::sync::Arc;

    struct HomeAuthority {
        members: MongoAgentOwnership,
        claims: Collection<Document>,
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
            Ok(self
                .claims
                .find_one(doc! {
                    "_id": "global-home-fixture",
                    "member": &lease.member_instance_id,
                    "revision": i64::try_from(lease.placement_revision).unwrap(),
                    "fence": i64::try_from(lease.fence).unwrap(),
                })
                .await
                .map_err(unavailable)?
                .is_some())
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
            claims: db.collection("fixture_home_cleanup"),
        };
        let leader = claim(&authority.claims, "first-manager", 1).await;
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
                let stored = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
                inventory = HomeInventory::new(
                    leader.clone(),
                    BindingResources::from_global_authority([&stored], &[]),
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
                let successor = claim(&authority.claims, "second-manager", 2).await;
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
        close(db).await;
    }

    async fn claim(collection: &Collection<Document>, member: &str, fence: i64) -> OrphanLease {
        collection
            .update_one(
                doc! {"_id": "global-home-fixture"},
                doc! { "$set": {"member": member, "revision": fence, "fence": fence} },
            )
            .upsert(true)
            .await
            .unwrap();
        OrphanLease {
            member_instance_id: member.into(),
            placement_revision: u64::try_from(fence).unwrap(),
            fence: u64::try_from(fence).unwrap(),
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

    async fn close(db: Database) {
        db.drop().await.unwrap();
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
