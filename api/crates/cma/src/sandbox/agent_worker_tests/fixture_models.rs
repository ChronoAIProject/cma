use super::*;

pub(super) const DEPLOYMENT_ID: &str = "lifecycle-test";

pub(super) fn sandbox(id: &SandboxId, owner: SubjectId, stamp: &str) -> Sandbox {
    Sandbox {
        id: id.clone(),
        owner,
        name: format!("research-{id}"),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId::generate(),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: vec![ServiceId::new("ornn-api")],
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 1,
                max_agents_per_workspace: 8,
                workspace_profiles: Vec::new(),
                software_install_commands: Vec::new(),
                environment_variables: Vec::new(),
            },
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: vec![ServiceId::new("ornn-api")],
            key_generation: 3,
            delivered: true,
            current: Some(SandboxCredentialAuthority {
                generation: 3,
                provider_key_id: "provider-key-3".into(),
                provider_state_version: 3,
                issued_at: stamp.into(),
                expires_at: stamp.into(),
                grant_fingerprint: "b".repeat(64),
            }),
            pending: None,
            revoke_debt: Vec::new(),
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(stamp.into()),
        limits: SandboxLimits {
            max_workspaces: 1,
            max_agents_per_workspace: 8,
        },
        lifecycle: Default::default(),
        last_activity_at: stamp.into(),
        created_at: stamp.into(),
        updated_at: stamp.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    }
}

pub(super) fn workspace(
    id: WorkspaceId,
    sandbox_id: SandboxId,
    owner: SubjectId,
    path: String,
    resolved_commit: String,
    stamp: &str,
) -> Workspace {
    Workspace {
        id,
        sandbox_id,
        owner,
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId::generate(),
            revision: 1,
            digest: "c".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: Vec::new(),
                agent_profiles: Vec::new(),
            },
        },
        name: "project".into(),
        path,
        source: WorkspaceSource::Empty,
        resolved_commit: Some(resolved_commit),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(stamp.into()),
        next_worktree_number: 1,
        created_at: stamp.into(),
        ready_at: Some(stamp.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

pub(super) fn sandbox_spec(sandbox: &Sandbox) -> SandboxSpec {
    SandboxSpec {
        home_volume: sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .map(Box::new),
        sandbox_id: sandbox.id.to_string(),
        capacity: SandboxCapacity {
            cpu_millis: sandbox.profile.content.cpu_millis,
            memory_mib: sandbox.profile.content.memory_mib,
        },
        environment: BTreeMap::new(),
        reaches: sandbox
            .credential
            .reaches
            .iter()
            .map(ToString::to_string)
            .collect(),
        own_credential: false,
        created_by: Some(DEPLOYMENT_ID.into()),
        ..SandboxSpec::default()
    }
}

pub(super) fn agent_profile(skills: Vec<SkillRef>) -> AgentProfileSnapshot {
    AgentProfileSnapshot {
        id: AgentProfileId::generate(),
        revision: 1,
        digest: "d".repeat(64),
        content: AgentProfileContent {
            isolated_agent: false,
            model: Some("gpt-test".into()),
            thinking_effort: ThinkingEffort::High,
            permission_level: PermissionLevel::Autonomous,
            skills,
            system_prompt: "Be exact.".into(),
        },
    }
}

#[derive(Default)]
pub(super) struct ScriptedSkills {
    results: Mutex<VecDeque<Result<Vec<AgentSkill>, AgentSkillResolutionError>>>,
    pub(super) locators: Mutex<VecDeque<Vec<String>>>,
    pub(super) calls: AtomicUsize,
}

impl ScriptedSkills {
    pub(super) fn new(
        results: impl IntoIterator<Item = Result<Vec<AgentSkill>, AgentSkillResolutionError>>,
    ) -> Arc<Self> {
        let results: VecDeque<_> = results.into_iter().collect();
        let locators = results
            .iter()
            .filter_map(|result| result.as_ref().ok())
            .map(|skills| {
                skills
                    .iter()
                    .map(|skill| skill.source_url.clone())
                    .collect()
            })
            .collect();
        Arc::new(Self {
            results: Mutex::new(results),
            locators: Mutex::new(locators),
            calls: AtomicUsize::new(0),
        })
    }
}

#[async_trait::async_trait]
impl AgentSkillResolver for ScriptedSkills {
    async fn resolve(
        &self,
        _sandbox: &Sandbox,
        _references: &[SkillRef],
    ) -> Result<Vec<ResolvedAgentSkill>, AgentSkillResolutionError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
            .expect("scripted skill result")
            .map(|skills| {
                skills
                    .into_iter()
                    .map(|skill| ResolvedAgentSkill {
                        source: SkillSource::Ornn,
                        id: SkillId::new(skill.id),
                        name: skill.name,
                        version: skill.version.expect("resolved literal"),
                        archive_sha256: skill.archive_sha256,
                    })
                    .collect()
            })
    }

    fn runtime_skills(
        &self,
        material: &[ResolvedAgentSkill],
    ) -> Result<Vec<AgentSkill>, AgentSkillResolutionError> {
        let locators = self
            .locators
            .lock()
            .unwrap()
            .pop_front()
            .expect("scripted runtime locators");
        Ok(material
            .iter()
            .zip(locators)
            .map(|(skill, source_url)| AgentSkill {
                id: skill.id.as_str().to_owned(),
                name: skill.name.clone(),
                version: Some(skill.version.clone()),
                archive_sha256: skill.archive_sha256.clone(),
                source_url,
            })
            .collect())
    }
}

pub(super) async fn exercise_failed_startup(
    lose_ack: bool,
    prompt: super::context_overlap_fixture::StartupPrompt,
) {
    use super::context_overlap_fixture::{admit_rollback_agent, StartupPrompt};
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use crate::sandbox::agent_worker::support::effects::AgentOperationClaim;
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, OperationContext, OperationResource, QuiescenceTarget, RollbackCause,
    };
    use crate::store::agent_log_segments::startup_failure::{
        tests::{
            assert_publication, check_binding_changes, check_omitted_command, check_replay_funding,
            configure_funding, open_pin, refuse_mismatched_open_pins, transfer_rollback_custody,
        },
        MongoAgentStartupCustody,
    };
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
    use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::bson::{doc, Document};

    use layer3_adapter::wire::v4::{PurgeAgentSlotPayload, PurgeAgentSlotRequest, WorktreeTarget};

    let uri = if lose_ack {
        std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("C3 MongoDB failpoint fixture is required")
    } else {
        std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("C3 MongoDB replica set fixture is required")
    };
    let observer = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let app = format!("c3-w18-{}", uuid::Uuid::new_v4().simple());
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let transactions = Arc::new(AtomicUsize::new(0));
    let traced = transactions.clone();
    options.command_event_handler = Some(mongodb::event::EventHandler::callback(move |event| {
        if matches!(event, mongodb::event::command::CommandEvent::Started(event)
            if event.command.get_bool("startTransaction").ok() == Some(true))
        {
            traced.fetch_add(1, Ordering::Relaxed);
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let fixture = Fixture::new(client.clone()).await;
    let database = fixture.database.name();
    configure_funding(&fixture.database, &fixture.harness.workspace.owner).await;
    let agent = admit_rollback_agent(&fixture, &client, prompt).await;
    let store = &fixture.harness.store;
    let custody = MongoAgentStartupCustody::new(store.clone());
    let authority = fixture.authority(&agent).await;
    let shard = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id: shard,
        placement_revision: 1,
    };
    let scope = WorkScope {
        member_instance_id: "fixture-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 1,
    };
    let admin = observer.database("admin");

    authority
        .run(async {
            let mut claim = store
                .claim_in(&scope, &candidate, SystemTime::now(), None)
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .unwrap();
            assert_eq!(claim.first_command.is_some(), prompt != StartupPrompt::None);
            assert_eq!(claim.first_command_hold.is_some(), prompt != StartupPrompt::None);
            assert_eq!(claim.agent.conversation.first_message.as_ref().and_then(|first| first.common_binding.as_ref()).is_some(), matches!(prompt, StartupPrompt::Trigger | StartupPrompt::Onboarding));
            let agents = fixture.database.collection::<Document>("agents");
            let cause = RollbackCause::EffectRefused;
            let state = fixture
                .harness
                .adapter
                .runtime_status(&fixture.harness.runtime)
                .await
                .unwrap();
            let workspace = WorktreeTarget {
                workspace: claim.workspace.name.clone(),
                name: claim.worktree.name.clone(),
            };
            let (payload, provenance) = open_pin(&claim, &state, &workspace);
            let mut fields = doc! {"op_lease.phase": "fencing_rollback",
            "op_rollback_cause": mongodb::bson::serialize_to_bson(&cause).unwrap()};
            if !lose_ack {
                fields.insert("startup_open_payload", &payload);
                fields.insert("startup_open_provenance", &provenance);
            }
            let mut session = client.start_session().await.unwrap();
            crate::store::start_transaction(&mut session).await.unwrap();
            assert_eq!(
                transition_with_fence_where(
                    &agents,
                    &mut session,
                    claim.agent.id.as_str(),
                    claim.lease.op_fence,
                    "starting",
                    doc! {"op_lease.phase": "executing"},
                    doc! {"$set": fields},
                )
                .await
                .unwrap(),
                TransitionOutcome::Applied
            );
            session.commit_guarded().await.unwrap();
            claim.lease.phase = OpExecPhase::FencingRollback;
            let mut context = OperationContext {
                sandbox_id: agent.sandbox_id.clone(),
                resource: OperationResource::Agent(agent.id.to_string()),
                lease: claim.lease.clone(),
                owner_epoch: claim.receiver_epoch.unwrap(),
                runtime_generation: state.generation,
                attempt: 0,
                quiescence_target: QuiescenceTarget::AgentSlot {
                    runtime_id: fixture.harness.runtime.0.clone(),
                    boot_id: state.boot_id.clone(),
                    slot: agent.id.to_string(),
                    authority_fence: claim.lease.op_fence,
                },
            };
            let current = || authority.is_current();
            if !lose_ack {
                refuse_mismatched_open_pins(&agents, &custody, &claim, &context, &payload, &provenance, &current).await;
            }
            check_binding_changes(&fixture.database, &claim, async || {
                assert!(custody.reserve_startup_purge(&claim, &context, &current).await.unwrap_or_else(|error| {
                    assert!(matches!(error, SandboxStoreError::Corrupt(_)));
                    None
                }).is_none());
            }).await;
            let mut reserved = custody
                .reserve_startup_purge(&claim, &context, &current)
                .await
                .unwrap()
                .unwrap();
            if !lose_ack {
                let prior_fence = reserved.authority_fence;
                let pinned_origin = reserved.provenance.clone();
                transfer_rollback_custody(&client, &agents, &mut claim, &mut context).await;
                reserved = custody.reserve_startup_purge(&claim, &context, &current).await.unwrap().unwrap();
                assert!(reserved.authority_fence > prior_fence);
                assert_eq!(reserved.provenance, pinned_origin);
            }
            let request = PurgeAgentSlotRequest::new_v4(
                reserved.authority_fence,
                PurgeAgentSlotPayload {
                    rt_op_id: context.quiescence_key().to_string(),
                    slot: AgentSlot::new(agent.id.as_str()),
                    worktree: Some(workspace),
                },
                reserved.provenance,
            );
            let receipt = fixture
                .harness
                .adapter
                .purge_agent_slot(&fixture.harness.runtime, &request)
                .await
                .unwrap();
            let mut wrong_fence = receipt.clone();
            wrong_fence.authority_fence = request.authority_fence.checked_add(1).unwrap();
            let mut wrong_key = receipt.clone();
            wrong_key.receipt.rt_op_id.push_str("-different-effect");
            let mut wrong_slot = receipt.clone();
            wrong_slot.receipt.slot = AgentSlot::new("agt_different_slot");
            for (field, mismatched) in [
                ("fence", wrong_fence),
                ("effect key", wrong_key),
                ("slot", wrong_slot),
            ] {
                assert!(
                    matches!(
                        AgentOperationClaim::verify_purge_reply(&context, &request, mismatched),
                        Err(cma_operation_runner::fenced_timeout::ExecError::MismatchedProof)
                    ),
                    "Purge accepted a mismatched {field}"
                );
            }
            let proof = AgentOperationClaim::verify_purge_reply(&context, &request, receipt)
                .unwrap();

            let proof = crate::store::startup_open::StartupRollbackProof::Purged(proof);

            if lose_ack {
                admin.run_command(doc! {
                "configureFailPoint": "failCommand", "mode": "alwaysOn",
                "data": {
                    "failCommands": ["commitTransaction"], "appName": &app,
                    "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                        "errmsg": "injected startup failure commit acknowledgement loss"},
                },
            }).await.unwrap();
                let before = transactions.load(Ordering::Relaxed);
                let ambiguous = custody
                    .publish_failed_startup(&claim, &context, &proof, cause, &current)
                    .await;
                admin
                    .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
                    .await
                    .unwrap();
                assert!(
                    matches!(ambiguous, Err(SandboxStoreError::Unavailable(_))),
                    "{ambiguous:?}"
                );
                assert_eq!(transactions.load(Ordering::Relaxed) - before, 2);
                // The injected acknowledgement skips the majority wait. Order the
                // independent majority reader after the server's commit.
                fixture.database.collection::<Document>("fixture_majority_barrier")
                    .insert_one(doc! { "_id": "after_ambiguous_commit" })
                    .write_concern(mongodb::options::WriteConcern::majority())
                    .await.unwrap();
                assert_publication(&observer, database, &claim, true).await;
            } else {
                let id = doc! {"_id": agent.id.as_str()};
                agents.update_one(id.clone(), doc! {"$set": {"startup_open_provenance.runtime.boot_id": "different-after-purge"}}).await.unwrap();
                assert!(matches!(custody.publish_failed_startup(&claim, &context, &proof, cause, &current).await, Err(SandboxStoreError::Corrupt(_))));
                assert_publication(&observer, database, &claim, false).await;
                agents.update_one(id, doc! {"$set": {"startup_open_provenance": &provenance}}).await.unwrap();
                if prompt != StartupPrompt::None {
                    check_omitted_command(&client, database, &claim, async |bad| {
                        custody.publish_failed_startup(bad, &context, &proof, cause, &current).await
                    }).await;
                }
                check_binding_changes(&fixture.database, &claim, async || {
                    assert!(matches!(
                        custody.publish_failed_startup(&claim, &context, &proof, cause, &current).await,
                        Ok(Confirmed::Superseded) | Err(SandboxStoreError::Corrupt(_))
                    ));
                }).await;
                assert_eq!(
                    custody
                        .publish_failed_startup(&claim, &context, &proof, cause, &current)
                        .await
                        .unwrap(),
                    Confirmed::Applied(())
                );
            }
            check_replay_funding(&fixture.database, &claim, async || {
                let reason = if claim.first_command.is_some() {
                    "startup funding disagrees with its admission"
                } else {
                    "unexpected startup command funding"
                };
                assert_eq!(
                    custody.publish_failed_startup(&claim, &context, &proof, cause, &current).await,
                    Err(SandboxStoreError::Corrupt(reason.into())),
                );
            }).await;
            check_binding_changes(&fixture.database, &claim, async || {
                assert!(matches!(
                    custody.publish_failed_startup(&claim, &context, &proof, cause, &current).await,
                    Ok(Confirmed::Superseded) | Err(SandboxStoreError::Corrupt(_))
                ));
            }).await;
            assert_eq!(
                custody
                    .publish_failed_startup(&claim, &context, &proof, cause, &current)
                    .await
                    .unwrap(),
                Confirmed::Replayed(())
            );
            assert_publication(&observer, database, &claim, true).await;
        })
        .await
        .unwrap();
    fixture.database.drop().await.unwrap();
}
