use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use layer2_core::{
    Authorization, Caller, Capability, LaunchId, Page, PublicIdentity, RegisteredUser, StoreError,
    SubjectId, UserDirectory, UserDirectoryStore,
};

use cma_trigger::*;
use layer2_core::trigger_domain::test_support::{
    content, seed_profiles, trigger_store, Visibilities,
};
use layer2_core::trigger_domain::*;

const NOW: &str = "2026-09-05T00:00:00Z";

struct DirectoryStub {
    response: Result<Option<RegisteredUser>, StoreError>,
}

#[async_trait]
impl UserDirectoryStore for DirectoryStub {
    async fn observe(&self, _identity: &PublicIdentity) -> Result<(), StoreError> {
        Ok(())
    }

    async fn user(&self, _subject: &SubjectId) -> Result<Option<RegisteredUser>, StoreError> {
        self.response.clone()
    }

    async fn list(
        &self,
        _query: &layer2_core::DirectoryQuery,
    ) -> Result<Page<RegisteredUser>, StoreError> {
        Ok(Page {
            items: Vec::new(),
            next_cursor: None,
        })
    }
}

fn directory(response: Result<Option<RegisteredUser>, StoreError>) -> Arc<UserDirectory> {
    UserDirectory::new(Arc::new(DirectoryStub { response }))
}

fn publisher(subject: SubjectId) -> Caller {
    Caller::new(subject, Authorization::new([Capability::PublishTriggers]))
}

fn visitor_launch(trigger: &PublicTrigger, placement_id: Option<PlacementId>, key: char) -> Launch {
    Launch::new(visitor_launch_seed(trigger, placement_id, key)).unwrap()
}

fn visitor_launch_seed(
    trigger: &PublicTrigger,
    placement_id: Option<PlacementId>,
    key: char,
) -> LaunchSeed {
    LaunchSeed {
        trigger_id: trigger.trigger_id.clone(),
        revision_digest: trigger.revision.digest.clone(),
        public_id: trigger.public_id.clone(),
        owner: SubjectId::new("visitor"),
        authority: LaunchAuthorityClass::SandboxCreator,
        placement_id,
        referrer_origin: None,
        requirements: RequirementsSnapshot {
            services: Vec::new(),
            checked_at: NOW.into(),
        },
        review: ReviewRequirements {
            needs: Vec::new(),
            can_start_now: true,
        },
        trust: LaunchTrustManifest::none(),
        resolution: LaunchResolution::pending(),
        has_first_message: true,
        command_key_hash: key.to_string().repeat(64),
        command_fingerprint: key.to_ascii_uppercase().to_string().repeat(64),
        created_at: NOW.into(),
    }
}

#[tokio::test]
async fn launch_store_documents_preserve_admission_marker() {
    use cma_trigger::launch_store_documents::{launch_document, read_launch};
    use mongodb::bson::Bson;

    let seed = seed_profiles(Visibilities::default(), true).await;
    let definitions = Arc::new(trigger_store(&seed));
    let launches = Arc::new(InMemoryLaunchStore::new(definitions.clone()));
    let service = TriggerService::new(definitions, launches, directory(Ok(None)));
    let owner = publisher(seed.owner);
    let trigger = service.create(&owner, content(seed.target)).await.unwrap();
    let trigger = service.publish(&owner, &trigger.id, 1).await.unwrap();
    let launch = visitor_launch(&trigger, None, 'a');

    let legacy = launch_document(&launch, 7, false).unwrap();
    assert!(!legacy.contains_key("home_capacity_admission"));
    let decoded = read_launch(&legacy).unwrap();
    assert_eq!(decoded.launch, launch);
    assert_eq!(decoded.mutation_version, 7);
    assert!(!decoded.home_capacity_admission);

    let admitted = launch_document(&launch, 7, true).unwrap();
    assert_eq!(
        admitted.get("home_capacity_admission"),
        Some(&Bson::Boolean(true))
    );
    assert!(read_launch(&admitted).unwrap().home_capacity_admission);

    for marker in [Bson::Boolean(false), Bson::Int32(1), Bson::Null] {
        let mut corrupt = admitted.clone();
        corrupt.insert("home_capacity_admission", marker);
        assert_eq!(
            read_launch(&corrupt),
            Err(LaunchStoreError::Corrupt(
                "invalid Launch home capacity marker".into()
            ))
        );
    }
}

#[tokio::test]
async fn launch_store_documents_require_exact_nullable_fields() {
    use cma_trigger::launch_store_documents::{launch_document, read_launch};
    use mongodb::bson::Bson;

    let seed = seed_profiles(Visibilities::default(), true).await;
    let definitions = Arc::new(trigger_store(&seed));
    let launches = Arc::new(InMemoryLaunchStore::new(definitions.clone()));
    let service = TriggerService::new(definitions, launches, directory(Ok(None)));
    let owner = publisher(seed.owner);
    let trigger = service.create(&owner, content(seed.target)).await.unwrap();
    let trigger = service.publish(&owner, &trigger.id, 1).await.unwrap();
    let mut launch_seed = visitor_launch_seed(&trigger, None, 'a');
    launch_seed.has_first_message = false;
    let mut launch = Launch::new(launch_seed).unwrap();
    let mismatch = LaunchStoreError::Corrupt(
        "Launch query fields disagree with its aggregate record".into(),
    );
    let mut document = launch_document(&launch, 1, false).unwrap();
    assert_eq!(read_launch(&document).unwrap().mutation_version, 1);

    for (field, wrong_type) in [
        ("work_lease_holder", Bson::Int32(1)),
        ("work_lease_fence", Bson::Int32(1)),
        ("work_lease_expires_at", Bson::Int32(1)),
        ("ready_at", Bson::Int32(1)),
    ] {
        let mut changed = document.clone();
        assert_eq!(changed.remove(field), Some(Bson::Null));
        assert_eq!(read_launch(&changed), Err(mismatch.clone()), "{field}");
        changed.insert(field, wrong_type);
        assert_eq!(read_launch(&changed), Err(mismatch.clone()), "{field}");
    }

    document.insert("mutation_version", 0_i64);
    assert_eq!(read_launch(&document), Err(mismatch.clone()));

    launch.work.next_fence = 8;
    launch.work.lease = Some(LaunchWorkLease {
        holder: "worker".into(),
        fence: 7,
        expires_at: "2026-09-05T00:01:00Z".into(),
    });
    let leased = launch_document(&launch, 1, false).unwrap();
    assert_eq!(leased.get_i64("work_lease_fence").unwrap(), 7);
    assert_eq!(read_launch(&leased).unwrap().launch, launch);
    for (field, replacements) in [
        (
            "work_lease_holder",
            [Bson::Null, Bson::String("other".into()), Bson::Int32(1)],
        ),
        (
            "work_lease_fence",
            [Bson::Null, Bson::Int64(8), Bson::Int32(7)],
        ),
        (
            "work_lease_expires_at",
            [
                Bson::Null,
                Bson::String("2026-09-05T00:02:00Z".into()),
                Bson::Int32(1),
            ],
        ),
    ] {
        for replacement in replacements {
            let mut changed = leased.clone();
            changed.insert(field, replacement);
            assert_eq!(read_launch(&changed), Err(mismatch.clone()), "{field}");
        }
    }

    document.insert("mutation_version", 1_i64);
    document.insert("ready_at", NOW);
    assert_eq!(read_launch(&document), Err(mismatch.clone()));

    launch.work.release_lease();
    launch
        .start(LaunchConfirmation {
            surface: LaunchConsentSurface::Review,
            trust_confirmed_digest: None,
            acknowledgements: Vec::new(),
            confirmed_at: NOW.into(),
        })
        .unwrap();
    for state in [
        LaunchState::SandboxPending,
        LaunchState::WorkspacePending,
        LaunchState::AgentPending,
        LaunchState::Ready,
    ] {
        launch.transition(state, NOW.into()).unwrap();
    }
    let mut ready = launch_document(&launch, 1, false).unwrap();
    assert_eq!(ready.get_str("ready_at").unwrap(), NOW);
    assert_eq!(read_launch(&ready).unwrap().launch, launch);
    ready.insert("ready_at", Bson::Null);
    assert_eq!(read_launch(&ready), Err(mismatch.clone()));
    ready.insert("ready_at", "2026-09-05T00:01:00Z");
    assert_eq!(read_launch(&ready), Err(mismatch));
}

#[tokio::test]
async fn trigger_documents_preserve_legacy_archive_and_tombstone_boundaries() {
    use cma_trigger::trigger_definition_documents::{
        read_revision, read_trigger, revision_document, trigger_document,
    };
    use layer2_core::trigger_domain::test_support::trigger;
    use mongodb::bson::{Bson, DateTime};

    let seed = seed_profiles(Visibilities::default(), true).await;
    let mut definition = trigger(seed.owner, seed.target);
    let mut revision = definition.publish(NOW.into()).unwrap();
    let mut stored = trigger_document(&definition, 1).unwrap();
    assert_eq!(stored.get("archived_at"), Some(&Bson::Null));
    assert_eq!(read_trigger(&stored).unwrap().trigger, definition);
    stored.remove("archived_at");
    assert_eq!(read_trigger(&stored).unwrap().trigger, definition);
    stored.insert("mutation_version", 0_i64);
    let definition_mismatch = "Trigger query fields disagree with its aggregate";
    assert_eq!(
        read_trigger(&stored).err(),
        Some(TriggerStoreError::Corrupt(definition_mismatch.into()))
    );
    stored.insert("mutation_version", 1_i64);
    stored.insert("archived_at", NOW);
    assert_eq!(
        read_trigger(&stored).err(),
        Some(TriggerStoreError::Corrupt(definition_mismatch.into()))
    );
    stored.insert("archived_at", Bson::Int64(1));
    assert_eq!(
        read_trigger(&stored).err(),
        Some(TriggerStoreError::Corrupt(definition_mismatch.into()))
    );

    let mut published = revision_document(&definition, &revision).unwrap();
    assert_eq!(read_revision(&published).unwrap().revision, revision);
    let bad_fence = "invalid publisher erasure fence authority";
    published.insert("account_erasure_fenced", false);
    assert_eq!(read_revision(&published).unwrap().revision, revision);
    published.insert("account_erasure_fenced_at", DateTime::from_millis(1));
    assert_eq!(
        read_revision(&published).err(),
        Some(TriggerStoreError::Corrupt(bad_fence.into()))
    );
    published.insert("account_erasure_fenced", true);
    assert_eq!(read_revision(&published).unwrap().revision, revision);
    published.insert("account_erasure_fenced_at", Bson::Null);
    assert_eq!(
        read_revision(&published).err(),
        Some(TriggerStoreError::Corrupt(bad_fence.into()))
    );

    revision.erase_publisher();
    let mut tombstone = revision_document(&definition, &revision).unwrap();
    let bad_tombstone = "invalid publisher tombstone authority";
    tombstone.insert("mutation_version", 1_i64);
    assert_eq!(
        read_revision(&tombstone).err(),
        Some(TriggerStoreError::Corrupt(bad_tombstone.into()))
    );
    tombstone.insert("owner", "deleted-account");
    assert_eq!(read_revision(&tombstone).unwrap().revision, revision);
    for invalid in [Bson::Int64(0), Bson::Int32(1), Bson::Null] {
        tombstone.insert("mutation_version", invalid);
        assert_eq!(
            read_revision(&tombstone).err(),
            Some(TriggerStoreError::Corrupt(bad_tombstone.into()))
        );
    }
    tombstone.remove("mutation_version");
    assert_eq!(
        read_revision(&tombstone).err(),
        Some(TriggerStoreError::Corrupt(bad_tombstone.into()))
    );

    definition.archive(NOW.into()).unwrap();
    let mut archived = trigger_document(&definition, 1).unwrap();
    assert_eq!(archived.get_str("archived_at").unwrap(), NOW);
    assert_eq!(read_trigger(&archived).unwrap().trigger, definition);
    archived.remove("archived_at");
    assert_eq!(
        read_trigger(&archived).err(),
        Some(TriggerStoreError::Corrupt(definition_mismatch.into()))
    );
}

#[tokio::test]
async fn owned_launch_snapshot_preserves_the_typed_identity_refusal() {
    use cma_trigger::launch_store_snapshots::require_owned_snapshot;

    let seed = seed_profiles(Visibilities::default(), true).await;
    let mut definition =
        layer2_core::trigger_domain::test_support::trigger(seed.owner, seed.target);
    let revision = definition.publish(NOW.into()).unwrap();
    let trigger = PublicTrigger {
        trigger_id: definition.id,
        public_id: definition.public_id.unwrap(),
        owner: definition.owner,
        availability: definition.availability,
        revision,
    };
    let launch = visitor_launch(&trigger, None, 'a');
    let mismatch = LaunchStoreError::Corrupt("owned Launch snapshot crossed its boundary".into());
    assert_eq!(
        require_owned_snapshot(&launch.id, &launch.owner, &launch),
        Ok(())
    );
    assert_eq!(
        require_owned_snapshot(&LaunchId("lch_other".into()), &launch.owner, &launch),
        Err(mismatch.clone())
    );
    assert_eq!(
        require_owned_snapshot(&launch.id, &SubjectId::new("other"), &launch),
        Err(mismatch)
    );
}

#[tokio::test]
async fn collections_require_publish_authority_while_owner_operations_use_ownership() {
    let seed = seed_profiles(Visibilities::default(), true).await;
    let definitions = Arc::new(trigger_store(&seed));
    let launches = Arc::new(InMemoryLaunchStore::new(definitions.clone()));
    let service = TriggerService::new(definitions, launches, directory(Ok(None)));
    let publisher = publisher(seed.owner.clone());
    let denied = Caller::new(seed.owner.clone(), Authorization::none());
    assert_eq!(
        service.create(&denied, content(seed.target.clone())).await,
        Err(TriggerServiceError::Forbidden)
    );
    assert_eq!(
        service.list(&denied, &TriggerPageRequest::default()).await,
        Err(TriggerServiceError::Forbidden)
    );

    let created = service
        .create(&publisher, content(seed.target.clone()))
        .await
        .unwrap();
    assert_eq!(created.owner, seed.owner);
    assert_eq!(
        service
            .list(&publisher, &TriggerPageRequest::default())
            .await
            .unwrap()
            .items,
        vec![created.clone()]
    );
    let owner = Caller::new(seed.owner.clone(), Authorization::none());
    assert_eq!(service.read(&owner, &created.id).await.unwrap(), created);
    let foreign = Caller::new(SubjectId::new("different-publisher"), Authorization::none());
    assert_eq!(
        service.read(&foreign, &created.id).await,
        Err(TriggerServiceError::NotFound)
    );

    let mut changed = created.draft.clone();
    changed.presentation.title = "Changed title".into();
    let updated = service
        .update_draft(&owner, &created.id, 1, changed)
        .await
        .unwrap();
    assert_eq!(updated.draft_version, 2);
    let placement = service
        .create_placement(
            &owner,
            &created.id,
            "https://example.com/readme#run".into(),
            "README".into(),
        )
        .await
        .unwrap();
    assert_eq!(placement.source_url, "https://example.com/readme");
    service
        .retire_placement(&owner, &created.id, &placement.id)
        .await
        .unwrap();
    assert!(service
        .placements(&owner, &created.id, false)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        service
            .placements(&owner, &created.id, true)
            .await
            .unwrap()
            .len(),
        1
    );

    let published = service.publish(&owner, &created.id, 2).await.unwrap();
    assert_eq!(
        service.revisions(&owner, &created.id).await.unwrap(),
        vec![published.revision]
    );
    assert_eq!(
        service
            .retire(&owner, &created.id)
            .await
            .unwrap()
            .availability,
        TriggerAvailability::Retired
    );

    service.delete(&owner, &created.id).await.unwrap();
    assert_eq!(
        service.read(&owner, &created.id).await,
        Err(TriggerServiceError::NotFound)
    );

    let disposable = service
        .create(&publisher, content(seed.target))
        .await
        .unwrap();
    service.delete(&owner, &disposable.id).await.unwrap();
    assert_eq!(
        service.read(&owner, &disposable.id).await,
        Err(TriggerServiceError::NotFound)
    );
}

#[tokio::test]
async fn statistics_include_zero_and_unattributed_rows_and_match_transactional_totals() {
    let seed = seed_profiles(Visibilities::default(), true).await;
    let definitions = Arc::new(trigger_store(&seed));
    let launches = Arc::new(InMemoryLaunchStore::new(definitions.clone()));
    let service = TriggerService::new(definitions, launches.clone(), directory(Ok(None)));
    let owner = publisher(seed.owner.clone());
    let trigger = service
        .create(&owner, content(seed.target.clone()))
        .await
        .unwrap();
    let used = service
        .create_placement(
            &owner,
            &trigger.id,
            "https://example.com/used".into(),
            "Used".into(),
        )
        .await
        .unwrap();
    let unused = service
        .create_placement(
            &owner,
            &trigger.id,
            "https://example.com/unused".into(),
            "Unused".into(),
        )
        .await
        .unwrap();
    let public = service.publish(&owner, &trigger.id, 1).await.unwrap();
    for (placement_id, key) in [(Some(used.id.clone()), 'a'), (None, 'b')] {
        launches
            .admit_launch(LaunchAdmission {
                launch: visitor_launch(&public, placement_id, key),
                trigger: public.clone(),
                events: vec![LaunchEventKind::Created],
            })
            .await
            .unwrap();
    }

    let statistics = service.statistics(&owner, &trigger.id).await.unwrap();
    assert_eq!(
        statistics.totals,
        TriggerStats {
            launches_total: 2,
            agents_ready_total: 0,
        }
    );
    assert_eq!(
        statistics.placements,
        vec![
            LaunchPlacementStats {
                placement_id: Some(used.id),
                launches_total: 1,
                agents_ready_total: 0,
            },
            LaunchPlacementStats {
                placement_id: Some(unused.id),
                launches_total: 0,
                agents_ready_total: 0,
            },
            LaunchPlacementStats {
                placement_id: None,
                launches_total: 1,
                agents_ready_total: 0,
            },
        ]
    );
    assert_eq!(
        service
            .statistics(&publisher(SubjectId::new("stranger")), &trigger.id)
            .await,
        Err(TriggerServiceError::NotFound)
    );
}

#[tokio::test]
async fn statistics_refuse_unknown_placements_and_counter_drift() {
    let seed = seed_profiles(Visibilities::default(), true).await;
    let definitions = Arc::new(trigger_store(&seed));
    let launches = Arc::new(InMemoryLaunchStore::new(definitions.clone()));
    let service = TriggerService::new(definitions.clone(), launches.clone(), directory(Ok(None)));
    let owner = publisher(seed.owner.clone());
    let trigger = service
        .create(&owner, content(seed.target.clone()))
        .await
        .unwrap();
    let public = service.publish(&owner, &trigger.id, 1).await.unwrap();
    launches
        .admit_launch(LaunchAdmission {
            launch: visitor_launch(
                &public,
                Some(PlacementId("plc_not_owned_by_trigger".into())),
                'a',
            ),
            trigger: public,
            events: vec![LaunchEventKind::Created],
        })
        .await
        .unwrap();
    let error = service.statistics(&owner, &trigger.id).await.unwrap_err();
    assert_eq!(error.code(), "stored_trigger_corrupt");
    assert!(error.to_string().contains("unknown placement"));

    let clean = service.create(&owner, content(seed.target)).await.unwrap();
    service.publish(&owner, &clean.id, 1).await.unwrap();
    definitions
        .record_launch(&clean.id)
        .await
        .expect("the store counter can expose drift independently");
    let error = service.statistics(&owner, &clean.id).await.unwrap_err();
    assert_eq!(error.code(), "stored_trigger_corrupt");
    assert!(error.to_string().contains("do not match"));
}

struct StatisticsStore {
    rows: Vec<LaunchPlacementStats>,
    reads: Mutex<Vec<TriggerId>>,
}

#[async_trait]
impl LaunchStore for StatisticsStore {
    async fn placement_stats(
        &self,
        trigger_id: &TriggerId,
    ) -> Result<Vec<LaunchPlacementStats>, LaunchStoreError> {
        self.reads.lock().unwrap().push(trigger_id.clone());
        Ok(self.rows.clone())
    }

    async fn admit_launch(
        &self,
        _: LaunchAdmission,
    ) -> Result<LaunchAdmissionResult, LaunchStoreError> {
        panic!("unexpected admission")
    }

    async fn launch_by_command(
        &self,
        _: &SubjectId,
        _: &PublicTriggerId,
        _: &str,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        panic!("unexpected command lookup")
    }

    async fn launch(
        &self,
        _: &LaunchId,
        _: &SubjectId,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        panic!("unexpected Launch lookup")
    }

    async fn list_launches(
        &self,
        _: &SubjectId,
        _: &LaunchPageRequest,
    ) -> Result<LaunchPage, LaunchStoreError> {
        panic!("unexpected Launch listing")
    }

    async fn commit_launch(&self, _: LaunchCommit) -> Result<Launch, LaunchStoreError> {
        panic!("unexpected commit")
    }

    async fn launch_events(
        &self,
        _: &LaunchId,
        _: &SubjectId,
        _: u64,
        _: u16,
    ) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
        panic!("unexpected event read")
    }

    async fn due_launches(&self, _: &str, _: u16) -> Result<Vec<LaunchId>, LaunchStoreError> {
        panic!("unexpected work read")
    }

    async fn claim_launch(
        &self,
        _: &LaunchId,
        _: &str,
        _: String,
        _: String,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        panic!("unexpected claim")
    }
}

#[tokio::test]
async fn statistics_preserve_store_row_refusals_and_owner_scope() {
    let seed = seed_profiles(Visibilities::default(), true).await;
    let definitions = Arc::new(trigger_store(&seed));
    let owner = publisher(seed.owner.clone());
    let setup = TriggerService::new(
        definitions.clone(),
        Arc::new(InMemoryLaunchStore::new(definitions.clone())),
        directory(Ok(None)),
    );
    let trigger = setup.create(&owner, content(seed.target)).await.unwrap();
    let placement = setup
        .create_placement(
            &owner,
            &trigger.id,
            "https://example.com/placement".into(),
            "Placement".into(),
        )
        .await
        .unwrap();
    let row = |placement_id, launches_total, agents_ready_total| LaunchPlacementStats {
        placement_id,
        launches_total,
        agents_ready_total,
    };
    let cases = [
        (
            vec![
                row(Some(placement.id.clone()), 2, 1),
                row(Some(placement.id.clone()), 2, 1),
                row(None, 0, 1),
            ],
            "Launch statistics contain a duplicate placement row",
        ),
        (
            vec![
                row(Some(placement.id.clone()), 2, 1),
                row(Some(placement.id.clone()), 0, 1),
            ],
            "placement ready-Agent count exceeds its Launch count",
        ),
        (
            vec![
                row(None, 2, 1),
                row(Some(PlacementId("plc_foreign".into())), 2, 1),
                row(None, 2, 1),
            ],
            "Launch statistics reference unknown placement plc_foreign",
        ),
        (
            vec![row(None, 2, 1), row(None, 2, 1)],
            "Launch statistics contain duplicate unattributed rows",
        ),
    ];
    for (rows, expected) in cases {
        let store = Arc::new(StatisticsStore {
            rows,
            reads: Mutex::new(Vec::new()),
        });
        let service = TriggerService::new(definitions.clone(), store.clone(), directory(Ok(None)));
        assert_eq!(
            service
                .statistics(&publisher(SubjectId::new("stranger")), &trigger.id)
                .await,
            Err(TriggerServiceError::NotFound)
        );
        assert!(store.reads.lock().unwrap().is_empty());
        assert_eq!(
            service.statistics(&owner, &trigger.id).await,
            Err(TriggerServiceError::Corrupt(expected.into()))
        );
        assert_eq!(*store.reads.lock().unwrap(), vec![trigger.id.clone()]);
    }
}

#[tokio::test]
async fn preview_uses_directory_name_without_exposing_the_publisher_subject() {
    let seed = seed_profiles(Visibilities::default(), true).await;
    let definitions = Arc::new(trigger_store(&seed));
    let launches = Arc::new(InMemoryLaunchStore::new(definitions.clone()));
    let owner = publisher(seed.owner.clone());
    let base = TriggerService::new(definitions.clone(), launches.clone(), directory(Ok(None)));
    let trigger = base.create(&owner, content(seed.target)).await.unwrap();
    let public = base.publish(&owner, &trigger.id, 1).await.unwrap();

    let fallback = base.preview(&public.public_id).await.unwrap();
    assert_eq!(fallback.publisher_display_name, "CMA publisher");
    assert_ne!(fallback.publisher_display_name, seed.owner.as_str());

    let named = TriggerService::new(
        definitions.clone(),
        launches.clone(),
        directory(Ok(Some(RegisteredUser {
            identity: PublicIdentity {
                subject: seed.owner.clone(),
                display_name: Some("Ada Lovelace".into()),
                avatar_url: None,
            },
            first_seen_at: NOW.into(),
            last_seen_at: NOW.into(),
        }))),
    );
    assert_eq!(
        named
            .preview(&public.public_id)
            .await
            .unwrap()
            .publisher_display_name,
        "Ada Lovelace"
    );

    let unavailable = TriggerService::new(
        definitions,
        launches,
        directory(Err(StoreError::Unavailable("directory offline".into()))),
    );
    assert_eq!(
        unavailable
            .preview(&public.public_id)
            .await
            .unwrap_err()
            .code(),
        "trigger_service_unavailable"
    );
}

struct ErasingPublisher;
#[async_trait]
impl layer2_core::account_deletion::AccountStanding for ErasingPublisher {
    async fn erasing(
        &self,
        _: &SubjectId,
    ) -> Result<bool, layer2_core::account_deletion::AccountDeletionError> {
        Ok(true)
    }
}
#[tokio::test]
async fn standing_gate_denies_public_trigger_preview() {
    let seed = seed_profiles(Visibilities::default(), true).await;
    let definitions = Arc::new(trigger_store(&seed));
    let launches = Arc::new(InMemoryLaunchStore::new(definitions.clone()));
    let owner = publisher(seed.owner.clone());
    let service = TriggerService::new(definitions, launches, directory(Ok(None)));
    let trigger = service.create(&owner, content(seed.target)).await.unwrap();
    let public = service.publish(&owner, &trigger.id, 1).await.unwrap();
    let service = service.with_account_standing(Arc::new(ErasingPublisher));
    assert_eq!(
        service.preview(&public.public_id).await,
        Err(TriggerServiceError::Unavailable(
            "publisher is unavailable".into()
        ))
    );
}
