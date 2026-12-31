//! Mongo membership cursor I/O and the application reconciliation fixtures.
use super::corrupt;
use crate::store::agent_ownership::active_member;
use cma_sandbox_ops::sandbox::reconciliation_checkpoint::{
    advance_checkpoint, checkpoint_written, read_checkpoint, CheckpointRead, StoredPosition,
};
use layer2_core::{
    agent_ownership::{ScopedCursor, WorkScope},
    sandbox::SandboxStoreError,
};
#[cfg(test)]
use layer2_core::{
    sandbox::{
        store::{Page, PageRequest},
        Sandbox,
    },
    SandboxId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    Collection,
};
#[cfg(test)]
use std::collections::BTreeMap;

const STARTUP_CURSOR: &str = "startup_binding_cursor";

pub(super) enum StartupCheckpoint {
    Beginning,
    After(ScopedCursor<String>),
    Complete,
}

impl StartupCheckpoint {
    pub(super) async fn load(
        members: &Collection<Document>,
        scope: &WorkScope<'_>,
    ) -> Result<Self, SandboxStoreError> {
        let row = members
            .find_one(active_member(scope))
            .projection(doc! { STARTUP_CURSOR: 1 })
            .await
            .map_err(mongo_unavailable)?
            .ok_or(SandboxStoreError::Conflict)?;
        let Some(cursor) = row.get(STARTUP_CURSOR) else {
            return Ok(Self::Beginning);
        };
        let cursor = cursor
            .as_document()
            .ok_or_else(|| corrupt("invalid startup cursor"))?;
        let revision = cursor
            .get_i64("placement_revision")
            .ok()
            .and_then(|revision| u64::try_from(revision).ok())
            .ok_or_else(|| corrupt("invalid startup cursor placement revision"))?;
        let position = match cursor.get("after") {
            Some(Bson::Null) => StoredPosition::Null,
            Some(Bson::String(after)) => StoredPosition::Text(after),
            _ => StoredPosition::Invalid,
        };
        match read_checkpoint(revision, scope.placement_revision, position) {
            CheckpointRead::Beginning => Ok(Self::Beginning),
            CheckpointRead::Conflict => Err(SandboxStoreError::Conflict),
            CheckpointRead::Complete => Ok(Self::Complete),
            CheckpointRead::After(after) => Ok(Self::After(ScopedCursor {
                placement_revision: revision,
                after: after.to_owned(),
            })),
            CheckpointRead::Corrupt => Err(corrupt("invalid startup cursor position")),
        }
    }

    /// Keep progress on the expiring membership row. A restarted child in the
    /// same serving generation resumes here. A newer placement starts a fresh
    /// scan and ignores pages collected under the predecessor's authority.
    pub(super) async fn advance(
        members: &Collection<Document>,
        ownership: Option<&crate::store::agent_ownership::MongoAgentOwnership>,
        scope: &WorkScope<'_>,
        previous: Option<&ScopedCursor<String>>,
        next: Option<&ScopedCursor<String>>,
    ) -> Result<(), SandboxStoreError> {
        if !advance_checkpoint(scope, previous.map(cursor_bytes), next.map(cursor_bytes)) {
            return Err(SandboxStoreError::Conflict);
        }
        let revision =
            cma_am_mongo_primitives::signed(scope.placement_revision, "placement revision")
                .map_err(|detail| corrupt(&detail))?;
        let mut filter = active_member(scope);
        if let Some(previous) = previous {
            filter.insert("startup_binding_cursor.placement_revision", revision);
            filter.insert("startup_binding_cursor.after", &previous.after);
        } else {
            filter.insert(
                "$or",
                [
                    doc! { STARTUP_CURSOR: { "$exists": false } },
                    doc! { "startup_binding_cursor.placement_revision": { "$lt": revision } },
                ],
            );
        }
        let after = next.map_or(Bson::Null, |cursor| Bson::String(cursor.after.clone()));
        let update =
            doc! { "$set": { STARTUP_CURSOR: { "placement_revision": revision, "after": after } } };
        let result = crate::store::agent_ownership::admission::admit_member_update(
            members,
            ownership,
            scope.member_instance_id,
            filter,
            update,
            "reconcile_startup_checkpoint",
        )
        .await?;
        if !checkpoint_written(result.matched_count) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

fn cursor_bytes(cursor: &ScopedCursor<String>) -> ScopedCursor<&[u8]> {
    ScopedCursor {
        placement_revision: cursor.placement_revision,
        after: cursor.after.as_bytes(),
    }
}

fn mongo_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
#[derive(Clone, Default)]
pub(super) struct Authority {
    pub(super) request: PageRequest,
    pub(super) items: BTreeMap<SandboxId, Sandbox>,
}

#[cfg(test)]
impl Authority {
    pub(super) fn accept(&mut self, page: Page<Sandbox>) -> Result<bool, SandboxStoreError> {
        let mut previous = self.request.cursor.as_deref();
        for sandbox in &page.items {
            sandbox
                .validate()
                .map_err(|error| corrupt(&error.to_string()))?;
            if previous.is_some_and(|id| id >= sandbox.id.as_str())
                || self.items.contains_key(&sandbox.id)
            {
                return Err(corrupt("runtime authority scan is not strictly ordered"));
            }
            previous = Some(sandbox.id.as_str());
        }
        if page.items.len() > usize::from(self.request.limit)
            || page
                .next
                .as_ref()
                .is_some_and(|next| page.items.is_empty() || previous != Some(next.as_str()))
        {
            return Err(corrupt("runtime authority scan did not advance completely"));
        }
        self.items.extend(
            page.items
                .into_iter()
                .map(|sandbox| (sandbox.id.clone(), sandbox)),
        );
        self.request.cursor = page.next;
        Ok(self.request.cursor.is_none())
    }
}

#[cfg(test)]
pub(super) mod binding_fixture {
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::sandbox::reconciliation::binding_observation::{
        BindingObservation, MongoBindingPublisher, Publication,
    };
    use crate::sandbox::reconciliation::startup::ScopedBindingStore;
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
    use mongodb::bson::{self, doc, Bson, Document};
    use mongodb::{options::ClientOptions, Client};
    use std::time::SystemTime;
    use tokio::{
        sync::{watch, Notify},
        time::Instant,
    };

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
        let home_identity = sandbox
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap();
        serde_json::from_value(serde_json::json!({
            "sandbox_id": sandbox.id.to_string(),
            "generation": generation,
            "home_identity": home_identity,
            "boot_id": boot.to_string().repeat(32),
            "installation_ready": true,
            "credential_ready": true,
            "restore_pending": false,
            "agent_processes": 0,
        }))
        .unwrap()
    }

    pub(in crate::sandbox::reconciliation) async fn exercise_binding_publication(
        registered: bool,
        ambiguous: bool,
    ) {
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
        let members = db.collection::<Document>("cma_agent_manager_members");
        let publication_client = if ambiguous {
            let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
                .expect("CHRONO_TEST_MONGODB_FAILPOINT_URI must name the fixture primary");
            let mut options = ClientOptions::parse(uri).await.unwrap();
            options.app_name = Some(name.clone());
            Client::with_options(options).unwrap()
        } else {
            client.clone()
        };
        let publication_db = publication_client.database(&name);
        let publication_sandboxes = publication_db.collection("sandboxes");
        let publication_members = publication_db.collection("cma_agent_manager_members");
        let routing = DispatchRouting::fixture();
        let view = routing.snapshot(Instant::now()).unwrap();
        let scope = view.work_scope().unwrap();
        let (_shutdown, signal) = watch::channel(false);
        let wake = Notify::new();
        let publisher = MongoBindingPublisher {
            client: &publication_client,
            sandboxes: &publication_sandboxes,
            members: registered.then_some(&publication_members),
            ownership: None,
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
        current.hydrate_operation_lease(Some(current_lease.clone()));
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
        let observation = || BindingObservation {
            sandbox: &current,
            lease: Some(&current_lease),
            generation: 2,
            status: &current_boot,
            observed_at: SystemTime::now(),
        };
        if registered {
            let member = doc! { "_id": scope.member_instance_id };
            members
                .update_one(member.clone(), doc! { "$set": { "draining": true } })
                .await
                .unwrap();
            assert_eq!(
                publisher
                    .publish_binding(&scope, observation())
                    .await
                    .unwrap(),
                Publication::Superseded
            );
            assert_eq!(
                store.get_sandbox(&current.id).await.unwrap(),
                Some(current.clone())
            );
            members
                .update_one(member, doc! { "$set": { "draining": false } })
                .await
                .unwrap();
        }
        let timed_out_commit = || async {
            observation()
                .resolve_commit(
                    &publication_sandboxes,
                    std::time::Duration::from_millis(10),
                    std::future::pending(),
                )
                .await
        };
        let admin = publication_client.database("admin");
        let initial_failures = if ambiguous {
            let unanswered = timed_out_commit().await;
            assert!(
                matches!(unanswered, Err(layer2_core::sandbox::SandboxStoreError::Unavailable(detail)) if detail == "binding commit deadline exceeded")
            );
            assert_eq!(
                store.get_sandbox(&current.id).await.unwrap(),
                Some(current.clone())
            );
            assert!(futures_util::FutureExt::now_or_never(wake.notified()).is_none());
            assert!(matches!(
                super::StartupCheckpoint::load(&members, &scope)
                    .await
                    .unwrap(),
                super::StartupCheckpoint::Beginning
            ));
            let reply = admin
                .run_command(doc! {
                    "configureFailPoint": "failCommand",
                    "mode": "alwaysOn",
                    "data": {
                        "failCommands": ["commitTransaction"],
                        "appName": &name,
                        "blockConnection": true,
                        "blockTimeMS": 200_i32,
                        "writeConcernError": {
                            "code": 50_i32,
                            "codeName": "MaxTimeMSExpired",
                            "errmsg": "fixture commit acknowledgement unavailable",
                        },
                    },
                })
                .await
                .unwrap();
            Some(failure_count(&reply))
        } else {
            None
        };
        observation()
            .exercise_fixture_bindings(&publisher, &scope, false)
            .await;
        let publishing_at = Instant::now();
        let result = publisher.publish_binding(&scope, observation()).await;
        if let Some(initial_failures) = initial_failures {
            assert!(publishing_at.elapsed() >= std::time::Duration::from_millis(200));
            let reply = admin
                .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
                .await
                .unwrap();
            assert!(failure_count(&reply) > initial_failures);
            assert_eq!(timed_out_commit().await.unwrap(), Publication::Published);
            observation()
                .exercise_fixture_bindings(&publisher, &scope, true)
                .await;
            assert_eq!(timed_out_commit().await.unwrap(), Publication::Published);
            assert!(futures_util::FutureExt::now_or_never(wake.notified()).is_none());
        }
        assert_eq!(result.unwrap(), Publication::Published);
        publisher.wake_sandbox(&current.id);
        assert!(futures_util::FutureExt::now_or_never(wake.notified()).is_some());
        let row = store.get_sandbox(&current.id).await.unwrap().unwrap();
        assert_eq!(row.lifecycle.home, current.lifecycle.home);
        if ambiguous {
            observation()
                .check_unchanged(&publisher, &scope, &row, &name)
                .await;
        }
        let runtime = row.runtime.unwrap();
        assert_eq!(runtime.boot_id, Some(current_boot.boot_id));
        assert_eq!(
            runtime.runtime_version,
            old.runtime.unwrap().runtime_version
        );
        let published = successor.find_one(select).await.unwrap().unwrap();
        assert_eq!(
            published.get_document("op_lease").unwrap(),
            committed.get_document("op_lease").unwrap()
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

    fn failure_count(reply: &Document) -> i64 {
        match reply.get("count") {
            Some(Bson::Int64(count)) => *count,
            Some(Bson::Int32(count)) => i64::from(*count),
            _ => panic!("failpoint reply omitted its invocation count"),
        }
    }
}
