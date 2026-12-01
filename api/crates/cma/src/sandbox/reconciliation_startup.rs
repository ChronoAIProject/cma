//! Binding recovery runs under lifecycle worker supervision.

use super::authority::StartupCheckpoint;
use super::binding_holds::observation::{BindingObservation, Publication};
use super::{corrupt, SandboxReconciler};
use crate::agent_manager::shard_router::DispatchRouting;
use layer2_core::{
    agent_ownership::{ScopedCursor, WorkScope},
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{Page, PageRequest},
        Sandbox, SandboxStoreError,
    },
    sandbox_shard_id, SandboxId,
};
use mongodb::{bson::Document, Collection};
use std::time::{Duration, SystemTime};
use tokio::{sync::watch, time::Instant};

#[path = "reconciliation_startup_batch.rs"]
pub(super) mod batch;
#[path = "reconciliation_startup_binding.rs"]
mod binding;
#[path = "reconciliation_startup_targets.rs"]
pub(super) mod targets;

const BINDING_CONCURRENCY: usize = 8;
const PAGE_SIZE: u16 = 32;
const PAGE_ADMISSION: Duration = Duration::from_secs(8);

#[async_trait::async_trait]
pub(super) trait ScopedBindingStore: Send + Sync {
    /// Capture the admitted operation before starting provider inspection.
    async fn observed_lease(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError>;

    /// Fence membership and confirm the transaction before returning Published.
    async fn publish_binding(
        &self,
        scope: &WorkScope<'_>,
        observation: BindingObservation<'_>,
    ) -> Result<Publication, SandboxStoreError>;

    fn wake_sandbox(&self, id: &SandboxId);
}

pub(super) enum StartupPage {
    Settled { next: Option<ScopedCursor<String>> },
    Retry,
    AuthorityLost,
}

impl SandboxReconciler {
    pub(super) async fn advance_startup_recovery(
        &self,
        routing: &DispatchRouting,
        publisher: &dyn ScopedBindingStore,
        members: &Collection<Document>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<StartupPage, SandboxStoreError> {
        let Some(view) = routing.snapshot(Instant::now()) else {
            return Ok(StartupPage::AuthorityLost);
        };
        let Some(scope) = view.work_scope() else {
            return Ok(StartupPage::AuthorityLost);
        };
        if !scope_is_current(routing, &scope, shutdown) {
            return Ok(StartupPage::AuthorityLost);
        }
        let position = StartupCheckpoint::load(members, &scope).await?;
        if !scope_is_current(routing, &scope, shutdown) {
            return Ok(StartupPage::AuthorityLost);
        }
        let after = match &position {
            StartupCheckpoint::Beginning => None,
            StartupCheckpoint::After(cursor) => Some(cursor),
            StartupCheckpoint::Complete => return Ok(StartupPage::Settled { next: None }),
        };
        let page = self
            .recover_binding_page(routing, &scope, after, publisher, shutdown)
            .await?;
        if let StartupPage::Settled { next } = &page {
            if !scope_is_current(routing, &scope, shutdown) {
                return Ok(StartupPage::AuthorityLost);
            }
            StartupCheckpoint::advance(members, &scope, after, next.as_ref()).await?;
            if !scope_is_current(routing, &scope, shutdown) {
                return Ok(StartupPage::AuthorityLost);
            }
        }
        Ok(page)
    }

    /// Run one bounded page. The supervisor records its next cursor only on
    /// settlement and retains the current cursor on failure or interrupted drain.
    pub(super) async fn recover_binding_page(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<String>>,
        publisher: &dyn ScopedBindingStore,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<StartupPage, SandboxStoreError> {
        let current = || scope_is_current(routing, scope, shutdown);
        if !current() || after.is_some_and(|after| !scope.accepts_cursor(after)) {
            return Ok(StartupPage::AuthorityLost);
        }
        let admit_until = Instant::now() + PAGE_ADMISSION;
        let request = PageRequest::new(PAGE_SIZE, after.map(|after| after.after.clone()))?;
        let page = self
            .store
            .sandbox_runtime_authority_in(scope, &request)
            .await?;
        if !current() {
            return Ok(StartupPage::AuthorityLost);
        }
        validate_page(scope, &request, &page)?;
        let limit = match targets::independent(page.items.iter(), &[]) {
            Ok(handles)
                if self
                    .adapter
                    .startup_binding_headroom(&handles)
                    .is_some_and(|capacity| capacity >= handles.len()) =>
            {
                BINDING_CONCURRENCY
            }
            _ => 1,
        };
        let _holds_report = self.binding_holds.report_on_drop();
        let report = batch::run(
            page.items.iter(),
            limit,
            || !current() || Instant::now() >= admit_until,
            |sandbox| self.recover_binding_candidate(scope, publisher, sandbox, &current),
        )
        .await;
        tracing::debug!(
            placement_revision = scope.placement_revision,
            started = report.started,
            settled = report.settled,
            deferred = report.deferred,
            peak = report.peak,
            "scoped binding page processed"
        );
        if !current() {
            return Ok(StartupPage::AuthorityLost);
        }
        if let Some(error) = report.error {
            return Err(error);
        }
        if report.deferred != 0 || (report.settled_prefix == 0 && !page.items.is_empty()) {
            return Ok(StartupPage::Retry);
        }
        let after = if report.settled_prefix < page.items.len() {
            Some(page.items[report.settled_prefix - 1].id.to_string())
        } else {
            page.next
        };
        Ok(StartupPage::Settled {
            next: after.map(|after| ScopedCursor {
                placement_revision: scope.placement_revision,
                after,
            }),
        })
    }
}

pub(super) fn scope_is_current(
    routing: &DispatchRouting,
    scope: &WorkScope<'_>,
    shutdown: &watch::Receiver<bool>,
) -> bool {
    !*shutdown.borrow()
        && routing.snapshot(Instant::now()).is_some_and(|view| {
            view.work_scope()
                .is_some_and(|active| same_scope(scope, &active))
        })
}

fn same_scope(left: &WorkScope<'_>, right: &WorkScope<'_>) -> bool {
    left.member_instance_id == right.member_instance_id
        && left.protocol == right.protocol
        && left.placement_revision == right.placement_revision
        && left.buckets == right.buckets
}

fn validate_page(
    scope: &WorkScope<'_>,
    request: &PageRequest,
    page: &Page<Sandbox>,
) -> Result<(), SandboxStoreError> {
    let mut previous = request.cursor.as_deref();
    for sandbox in &page.items {
        let id = sandbox.id.as_str();
        if previous.is_some_and(|previous| previous >= id)
            || scope.buckets.binary_search(&sandbox_shard_id(id)).is_err()
        {
            return Err(corrupt(
                "startup binding page disagrees with its current shard scope",
            ));
        }
        sandbox
            .validate()
            .map_err(|error| corrupt(&error.to_string()))?;
        previous = Some(id);
    }
    if page.items.len() > usize::from(request.limit)
        || page
            .next
            .as_deref()
            .is_some_and(|next| page.items.is_empty() || previous != Some(next))
    {
        return Err(corrupt("startup binding page did not advance completely"));
    }
    Ok(())
}

#[cfg(test)]
mod b6b_mongo_contracts {
    use super::super::binding_holds::observation::{
        BindingObservation, MongoBindingPublisher, Publication,
    };
    use super::{DispatchRouting, ScopedBindingStore};
    use crate::store::agent_ownership::MongoAgentOwnership;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{database, fixture};
    use layer2_core::agent_ownership::{Member, OwnershipStore, PROTOCOL_VERSION};
    use layer2_core::sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        store::SandboxStore,
        Sandbox, SandboxHome,
    };
    use layer2_core::sandbox_shard_id;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt, RuntimeStatus};
    use mongodb::bson::{self, doc, Document};
    use mongodb::Client;
    use std::time::SystemTime;
    use tokio::{
        sync::{watch, Notify},
        time::Instant,
    };

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn home_inventory_spans_attempts_and_exposes_only_a_complete_set() {
        super::targets::mongo_fixture::multi_route_inventory().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn held_binding_keeps_its_home_while_independent_orphan_cleanup_continues() {
        super::targets::mongo_fixture::held_home_inventory().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6b_only_rank_zero_accepts_fresh_complete_global_home_inventory() {
        super::targets::mongo_fixture::leader_change_inventory().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn shutdown_joins_started_bindings_without_admitting_more() {
        super::batch::tests::mongo_fixture::exercise_startup_page(true).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6b_startup_yields_pages_after_readiness_and_revalidates_epoch() {
        super::batch::tests::mongo_fixture::exercise_startup_page(false).await;
    }

    fn attach_home(sandbox: &mut Sandbox, storage: &str) {
        let mut home = SandboxHome::reserve(
            &sandbox.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture".into(),
                capacity_gib: 1,
                template_name: "seed".into(),
                template_generation: "seed-uid".into(),
            },
        )
        .unwrap();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            request_sha256: home.request.computed_sha256(),
            volume_id: home.request.volume_id.clone(),
            storage_reference: storage.into(),
            storage_generation: format!("{storage}-uid"),
        })
        .unwrap();
        sandbox.lifecycle.home = Some(Box::new(home));
    }

    fn status(sandbox: &Sandbox, generation: u64, boot: char) -> RuntimeStatus {
        RuntimeStatus {
            agent_browser: false,
            agent_filesystem: false,
            agent_attachment_upload: false,
            agent_skill_install: false,
            agent_skill_upgrade: false,
            agent_model_catalog: false,
            agent_resource_preparation: false,
            agent_process_restart: false,
            exact_github_credential_route: false,
            github_repository_scope: false,
            sandbox_id: sandbox.id.to_string(),
            generation,
            home_identity: sandbox
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
            boot_id: boot.to_string().repeat(32),
            installation_ready: true,
            credential_ready: true,
            restore_pending: false,
            agent_processes: 0,
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6b_mongo_stale_binding_observation_cannot_replace_current_home() {
        exercise_binding_publication(true).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6b_standalone_publishes_under_the_sandbox_fence_without_a_member() {
        exercise_binding_publication(false).await;
    }

    async fn exercise_binding_publication(registered: bool) {
        let (client, name, store) = database().await;
        let (mut old, _) = fixture(&store, "sbx_binding_race").await;
        attach_home(&mut old, "original-home");
        old.revision += 1;
        store
            .save_sandbox(old.revision - 1, old.clone())
            .await
            .unwrap();
        let old_lease = ActiveOpLease::successor(
            None,
            "original-operation".into(),
            MajorOpKind::UpdateSandboxImage,
            "first-manager".into(),
            0,
        )
        .unwrap();
        let select = doc! {"_id": old.id.as_str()};
        let db = client.database(&name);
        let sandboxes = db.collection::<Document>("sandboxes");
        if registered {
            let ownership = MongoAgentOwnership::open(&client, &name).await.unwrap();
            ownership
                .register(Member {
                    instance_id: "fixture-member".into(),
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
        let members = db.collection("cma_agent_manager_members");
        let routing = DispatchRouting::fixture();
        let view = routing.snapshot(Instant::now()).unwrap();
        let scope = view.work_scope().unwrap();
        let (_shutdown, signal) = watch::channel(false);
        let wake = Notify::new();
        let publisher = MongoBindingPublisher {
            client: &client,
            sandboxes: &sandboxes,
            members: registered.then_some(&members),
            routing: &routing,
            shutdown: &signal,
            sandbox_admitted: &wake,
        };
        sandboxes
            .update_one(
                select.clone(),
                doc! { "$set": {
                    "shard_id": i32::from(sandbox_shard_id(old.id.as_str())),
                    "runtime_generation": 1_i64,
                    "op_lease": bson::serialize_to_bson(&old_lease).unwrap(),
                } },
            )
            .await
            .unwrap();

        let old_boot = status(&old, 1, 'a');
        let mut current = old.clone();
        attach_home(&mut current, "current-home");
        current.revision += 1;
        current.runtime.as_mut().unwrap().provision_generation = Some(2);
        current.lifecycle.runtime_generation_high_water = 2;
        let current_lease = old_lease
            .take_over("second-manager".into(), old_lease.lease_until_ms + 1)
            .unwrap();
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("CHRONO_TEST_MONGODB_URI must name a disposable replica set");
        let second = Client::with_uri_str(uri).await.unwrap();
        let successor = second.database(&name).collection::<Document>("sandboxes");
        let outcome = successor
            .update_one(
                select.clone(),
                doc! { "$set": {
                    "runtime_generation": 2_i64,
                    "revision": i64::try_from(current.revision).unwrap(),
                    "record": bson::serialize_to_bson(&current).unwrap(),
                    "op_lease": bson::serialize_to_bson(&current_lease).unwrap(),
                } },
            )
            .await
            .unwrap();
        assert_eq!(outcome.modified_count, 1);
        let observation = BindingObservation {
            sandbox: &old,
            lease: Some(&old_lease),
            generation: 1,
            status: &old_boot,
            observed_at: SystemTime::now(),
        };
        assert_eq!(
            publisher
                .publish_binding(&scope, observation)
                .await
                .unwrap(),
            Publication::StaleFence
        );
        assert!(futures_util::FutureExt::now_or_never(wake.notified()).is_none());
        assert_eq!(
            store.get_sandbox(&current.id).await.unwrap(),
            Some(current.clone())
        );
        let committed = successor.find_one(select.clone()).await.unwrap().unwrap();
        assert_eq!(
            committed.get_document("op_lease").unwrap(),
            &bson::serialize_to_document(&current_lease).unwrap()
        );

        let current_boot = status(&current, 2, 'b');
        let observation = BindingObservation {
            sandbox: &current,
            lease: Some(&current_lease),
            generation: 2,
            status: &current_boot,
            observed_at: SystemTime::now(),
        };
        assert_eq!(
            publisher
                .publish_binding(&scope, observation)
                .await
                .unwrap(),
            Publication::Published
        );
        let row = store.get_sandbox(&current.id).await.unwrap().unwrap();
        assert_eq!(row.lifecycle.home, current.lifecycle.home);
        let runtime = row.runtime.unwrap();
        assert_eq!(runtime.boot_id, Some(current_boot.boot_id));
        assert_eq!(
            runtime.runtime_version,
            old.runtime.unwrap().runtime_version
        );
        let published = successor.find_one(select).await.unwrap().unwrap();
        assert_eq!(
            published.get_document("op_lease"),
            committed.get_document("op_lease")
        );
        let member = members
            .find_one(doc! { "_id": "fixture-member" })
            .await
            .unwrap();
        if registered {
            assert_eq!(member.unwrap().get_i64("effect_revision").unwrap(), 1);
        } else {
            assert!(member.is_none());
        }
        db.drop().await.unwrap();
    }
}
