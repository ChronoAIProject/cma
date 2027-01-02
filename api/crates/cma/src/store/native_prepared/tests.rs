use super::*;
use futures_util::TryStreamExt;
use layer2_core::profiles::*;
use layer2_core::sandbox::store::*;
use layer2_core::sandbox::*;
use layer2_core::{ServiceId, SubjectId, WorkspaceProfileId};
use layer3_adapter::agent_sandbox::*;
use layer3_adapter::{
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope, RuntimeImage,
};

mod adopted_workspace_removal;

mod adoption_tests;
mod adoption_worker_stack_tests;
mod agent_replay_tests;
mod claim_race_tests;
mod fresh_machine_origin_tests;
mod guidance_revision_tests;
mod installation_transfer_tests;
mod machine_origin_tests;
pub(super) mod machine_tests;
mod model_tests;
pub(crate) mod open_ready_fixture;
#[path = "tests/private_profile.rs"]
pub(super) mod private_profile;
mod runtime_release_tests;
mod target_tests;
mod tool_enrollment_tests;
mod workspace_proof_tests;
mod wpv2_adopted_slot_tests;

const NOW: &str = "2026-09-05T00:00:00Z";
const LATER: &str = "2026-09-05T00:01:00Z";
const EXPIRED: &str = "2026-09-05T00:30:01Z";

fn lease_deadline() -> String {
    layer2_core::rfc3339_at(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
}

pub(in crate::store) fn plan() -> NativePreparedPlan {
    let profile = crate::store::agent_access_fixtures::sandbox("prepared")
        .profile
        .content;
    fixture_plan(profile, Vec::new(), ProvisioningExecution::default())
}

fn fixture_plan(
    profile: SandboxProfileContent,
    reaches: Vec<ServiceId>,
    execution: ProvisioningExecution,
) -> NativePreparedPlan {
    NativePreparedPlan::new(
        profile,
        WorkspaceProfileContent {
            location: WorkspaceLocation::Directory {
                name: "workspace".into(),
            },
            name: "workspace".into(),
            setup_commands: vec![],
            agent_profiles: vec![],
        },
        crate::agent_lifecycle::prepared_default_agent_profile().unwrap(),
        reaches,
        format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
        execution,
        HomeVolumePolicy {
            mode: HomeVolumeMode::NativeVctFullHomeV2,
            storage_class: "standard-rwo".into(),
            capacity_gib: 8,
            template_name: String::new(),
            template_generation: String::new(),
        },
    )
    .unwrap()
}

fn actual_profiles(
    plan: &NativePreparedPlan,
) -> (SandboxProfileSnapshot, WorkspaceProfileSnapshot) {
    let mut workspace = plan.warm.workspaces[0].profile.clone();
    workspace.id = WorkspaceProfileId("wsp_private_actual".into());
    workspace.content.agent_profiles.clear();
    workspace.digest = content_digest(&workspace.content).unwrap();
    let mut sandbox = plan.warm.profile.clone();
    sandbox.id = layer2_core::SandboxProfileId("sbp_private_actual".into());
    sandbox.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        workspace.id.clone(),
        workspace.revision,
    )];
    sandbox.digest = content_digest(&sandbox.content).unwrap();
    (sandbox, workspace)
}

fn fixture_home_scope() -> HomeVolumeScope {
    HomeVolumeScope::from_authority(
        "native-vct-empty-v1",
        &["open-ready-test", "default", "open-ready"],
    )
    .unwrap()
}

fn ready(record: Record) -> Record {
    ready_with_home_scope(record, fixture_home_scope())
}

fn ready_with_home_scope(mut record: Record, scope: HomeVolumeScope) -> Record {
    let warm = &mut record.payload;
    let mut home = SandboxHome::reserve(&warm.id, record.plan.home_policy.clone()).unwrap();
    home.request.scope = Some(scope);
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: RuntimeImage {
                    uri: record.plan.warm.runtime_version.clone(),
                    labels: std::collections::BTreeMap::from([
                        (layer3_adapter::RUNTIME_CONTRACT_LABEL.into(), "4".into()),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]),
                },
                cpu_millis: 1000,
                memory_mib: 2048,
                home: record.plan.home_policy.clone(),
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
        runtime_generation: 1,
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
    warm.home = Some(Box::new(home));
    warm.runtime = Some(RuntimeBinding {
        runtime_id: format!("runtime-{}", warm.id),
        runtime_version: record.plan.warm.runtime_version.clone(),
        provision_generation: Some(1),
        boot_id: Some("b".repeat(32)),
        bound_at: NOW.into(),
    });
    warm.state = WarmSandboxState::Ready;
    // These store tests exercise transfer of the recorded installation receipt.
    warm.installed_request_sha256 = Some("d".repeat(64));
    warm.workspaces[0].resolved_commit = Some("a".repeat(40));
    warm.workspaces[0].setup_ready = true;
    warm.workspaces[0].agents[0].skills = Some(vec![]);
    warm.workspaces[0].agents[0].conversation_id = Some("prepared-session".into());
    record.validate().unwrap();
    record
}

pub(in crate::store) fn unsettled_ready_doc() -> Document {
    let p = plan();
    let record = ready(Record {
        payload: WarmSandbox::new(p.warm.clone(), NOW.into()).unwrap(),
        plan: p,
        ownership: None,
    });
    document(&record).unwrap()
}

pub(in crate::store) fn settled_claimed_doc_for_sandbox(sandbox: &Sandbox) -> Document {
    settled_claimed_doc_with_home_scope(sandbox, fixture_home_scope())
}

pub(in crate::store) fn settled_claimed_doc_with_home_scope(
    sandbox: &Sandbox,
    scope: HomeVolumeScope,
) -> Document {
    let mut profile = crate::store::agent_access_fixtures::sandbox("prepared")
        .profile
        .content;
    profile
        .service_scopes
        .clone_from(&sandbox.profile.content.service_scopes);
    profile
        .software_install_commands
        .clone_from(&sandbox.profile.content.software_install_commands);
    let plan = fixture_plan(
        profile,
        sandbox.credential.reaches.clone(),
        sandbox.work.execution.unwrap_or_default(),
    );
    let mut record = settled_claimed_record(plan, scope);
    record.payload.installed_request_sha256 = Some(install_receipt_digest(&record.payload.plan));
    document(&record).unwrap()
}

impl crate::store::MongoSandboxStore {
    pub(crate) async fn claimed_prepared_create_fixture(&self, parent: Sandbox) -> Sandbox {
        let request = serde_json::json!({"name": "Prepared fixture"});
        self.claimed_create_fixture(parent, request).await
    }

    /// The Agent admits an automatic title, so its write-once owner title is unset.
    pub(crate) async fn claimed_automatic_title_create_fixture(&self, parent: Sandbox) -> Sandbox {
        let request = serde_json::json!({"name": "Prepared fixture", "title_mode": "automatic"});
        self.claimed_create_fixture(parent, request).await
    }
}

fn install_receipt_digest(plan: &WarmSandboxPlan) -> String {
    use sha2::{Digest, Sha256};

    // Follow the prepared runtime's durable CommandPlan hash encoding.
    let commands = &plan.profile.content.software_install_commands;
    let mut digest = Sha256::new();
    digest.update(b"chrono.install.request.v2\0");
    digest.update(plan.execution.command_timeout_seconds.to_be_bytes());
    digest.update(plan.execution.total_timeout_seconds.to_be_bytes());
    digest.update(layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES.to_be_bytes());
    digest.update(u32::try_from(commands.len()).unwrap().to_be_bytes());
    for command in commands {
        digest.update(u32::try_from(command.len()).unwrap().to_be_bytes());
        digest.update(command.as_bytes());
    }
    format!("{:x}", digest.finalize())
}

#[test]
fn claimed_create_fixture_receipt_binds_installation_command_and_timeout() {
    let mut sandbox = crate::store::agent_access_fixtures::sandbox("prepared");
    sandbox.work.execution = Some(ProvisioningExecution {
        command_timeout_seconds: 30,
        total_timeout_seconds: 60,
        ..Default::default()
    });
    let fixture = |sandbox: &Sandbox| {
        read(&settled_claimed_doc_for_sandbox(sandbox))
            .unwrap()
            .payload
    };
    let original = fixture(&sandbox);
    assert_eq!(
        original.installed_request_sha256.as_deref(),
        Some("09d6f660b3667bf129fc8c06ef8dd4575dca840477cad2f9476cf59e26586168")
    );
    let mut plan = original.plan;
    // Prepared reservations require empty commands. Exercise command encoding directly.
    plan.profile
        .content
        .software_install_commands
        .push("printf prepared".into());
    assert_eq!(
        install_receipt_digest(&plan),
        "340077274dbb77d7438ebd7cf95f8e575c740ce6c96ea6f3de3a2df8ec44afce"
    );
    let execution = sandbox.work.execution.as_mut().unwrap();
    execution.command_timeout_seconds = 31;
    assert_ne!(
        fixture(&sandbox).installed_request_sha256,
        original.installed_request_sha256
    );
}

fn settled_claimed_record(p: NativePreparedPlan, scope: HomeVolumeScope) -> Record {
    let mut record = ready_with_home_scope(
        Record {
            payload: WarmSandbox::new(p.warm.clone(), NOW.into()).unwrap(),
            plan: p,
            ownership: None,
        },
        scope,
    );
    let (sandbox, workspace) = actual_profiles(&record.plan);
    let agent_content = record.plan.warm.workspaces[0].agents[0].content.clone();
    record.payload.state = WarmSandboxState::Claimed;
    record.payload.revision += 1;
    record.ownership = Some(model::Ownership {
        owner: SubjectId::new("owner-1"),
        operation_id: "op-claim-1".into(),
        sandbox,
        workspace,
        agent_content,
        agent: None,
    });
    record
}

async fn database() -> (mongodb::Client, String, MongoSandboxStore) {
    let uri =
        std::env::var("CHRONO_TEST_MONGODB_URI").expect("requires local disposable replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_native_prepared_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    (client, name, store)
}
async fn records(store: &MongoSandboxStore) -> Vec<Record> {
    store
        .native_prepared
        .find(doc! {"kind":"reservation"})
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap()
        .iter()
        .map(|r| read(r).unwrap())
        .collect()
}
async fn publish_ready(store: &MongoSandboxStore) -> Record {
    let old = records(store)
        .await
        .into_iter()
        .find(|r| r.payload.state == WarmSandboxState::Preparing)
        .unwrap();
    let record = ready(old);
    let mut value = document(&record).unwrap();
    value.insert("lease_until", NOW);
    value.insert("lease_token", ready_receiver_token(&record));
    value.insert("check_after", LATER);
    store
        .native_prepared
        .replace_one(doc! {"_id":record.payload.id.as_str()}, value)
        .await
        .unwrap();
    record
}

fn ready_receiver_token(record: &Record) -> mongodb::bson::Document {
    doc! {
        "holder": "fixture-prepared-worker",
        "operation_id": format!("native-preparation:{}", record.payload.id),
        "originating_fence": 1_i64,
        "fence": 8_i64,
    }
}

/// Add a second Ready row and give it to another health attempt through the store.
pub(crate) async fn hold_second_ready_for_health(
    store: &MongoSandboxStore,
    plan: &NativePreparedPlan,
) -> SandboxId {
    let mut record = ready(Record {
        payload: WarmSandbox::new(plan.warm.clone(), NOW.into()).unwrap(),
        plan: plan.clone(),
        ownership: None,
    });
    record.payload.updated_at = layer2_core::now_rfc3339();
    let mut value = document(&record).unwrap();
    value.insert("lease_until", NOW);
    value.insert("lease_token", ready_receiver_token(&record));
    value.insert("check_after", NOW);
    store.native_prepared.insert_one(value).await.unwrap();
    let claim = store
        .claim_native_prepared_work_for(
            &layer2_core::now_rfc3339(),
            &lease_deadline(),
            [true, false],
        )
        .await
        .unwrap()
        .expect("second Ready row should have a health lease");
    assert_eq!(claim.record.id, record.payload.id);
    claim.record.id
}

async fn admission(
    store: &MongoSandboxStore,
    plan: &NativePreparedPlan,
    owner: &str,
    key: &str,
) -> SandboxAdmission {
    admit_lifecycle_fixture(store, plan, owner, key, lifecycle_input(plan)).await
}

pub(crate) async fn admit_existing_prepared(
    store: &MongoSandboxStore,
    plan: &NativePreparedPlan,
) -> Sandbox {
    open_ready_fixture::install_admission_routing(store);
    let request = admission(store, plan, "owner", "v2-production-adoption").await;
    let SandboxAdmissionResult::Created(parent) = store
        .commit_sandbox_admission_observing(request, layer2_core::now_rfc3339)
        .await
        .unwrap()
    else {
        panic!("expected fresh admission");
    };
    parent
}

async fn admit_lifecycle_fixture(
    store: &MongoSandboxStore,
    plan: &NativePreparedPlan,
    owner: &str,
    key: &str,
    input: crate::store::LifecycleInput,
) -> SandboxAdmission {
    let database = store.client.database(&store.sandboxes.namespace().db);
    let ops = crate::store::MongoAgentLifecycleStore::open(&database)
        .await
        .unwrap();
    let result = ops
        .create(&SubjectId::new(owner), key, input)
        .await
        .unwrap();
    let crate::store::CreateResult::Created(operation_id) = result else {
        panic!("new operation")
    };
    sandbox_admission(store, plan, owner, key, operation_id).await
}

fn lifecycle_input(plan: &NativePreparedPlan) -> crate::store::LifecycleInput {
    crate::store::LifecycleInput {
        behavior: crate::store::LifecycleBehavior::PromptRepository,
        managed_agent_instructions: Some(
            plan.warm.workspaces[0].agents[0]
                .content
                .system_prompt
                .clone(),
        ),
        setup_message: None,
        request: serde_json::from_value(
            serde_json::json!({"name":"Prepared test", "machine_included":plan.machine()}),
        )
        .unwrap(),
        resolved_image: plan.machine().then(|| plan.warm.runtime_version.clone()),
        capacity: Some(layer3_adapter::SandboxCapacity {
            cpu_millis: 1000,
            memory_mib: 2048,
        }),
        sandbox_availability: Default::default(),
        capabilities: vec![],
        actor: None,
    }
}

async fn sandbox_admission(
    store: &MongoSandboxStore,
    plan: &NativePreparedPlan,
    owner: &str,
    key: &str,
    operation_id: String,
) -> SandboxAdmission {
    sandbox_admission_with_profiles(store, plan, owner, key, operation_id, actual_profiles(plan))
        .await
}

async fn sandbox_admission_with_profiles(
    store: &MongoSandboxStore,
    plan: &NativePreparedPlan,
    owner: &str,
    key: &str,
    operation_id: String,
    (profile, workspace): (SandboxProfileSnapshot, WorkspaceProfileSnapshot),
) -> SandboxAdmission {
    let database = store.client.database(&store.sandboxes.namespace().db);
    private_profile::seed(
        store,
        &SubjectId::new(owner),
        key,
        "Prepared test",
        &plan.warm.workspaces[0].agents[0].content,
    )
    .await;
    let revision = WorkspaceProfileRevision {
        profile_id: workspace.id.clone(),
        revision: workspace.revision,
        content: workspace.content,
        digest: workspace.digest,
        published_at: NOW.into(),
    };
    database
        .collection::<Document>(crate::store::sandbox_mongo::WORKSPACE_PROFILE_REVISIONS)
        .replace_one(
            doc! {"_id":format!("{}:{:010}",revision.profile_id,revision.revision)},
            crate::store::profile_documents::revision_document(
                revision.profile_id.as_str(),
                revision.revision,
                &revision,
            )
            .unwrap(),
        )
        .upsert(true)
        .await
        .unwrap();
    let mut parent =
        crate::store::sandbox_admission_mongo_integration_tests::sandbox("sbx_cold", key);
    parent.name = "prepared".into();
    parent.owner = SubjectId::new(owner);
    parent.origin = SandboxOrigin::Lifecycle { operation_id };
    parent.profile = profile;
    parent.credential.reaches = plan.warm.reaches.clone();
    parent.credential.sign_in = SandboxSignInState::NotRequired;
    parent.limits = SandboxLimits {
        max_workspaces: 4,
        max_agents_per_workspace: 4,
    };
    SandboxAdmission::new(
        parent,
        SandboxAdmissionName::Allocate("prepared".into()),
        20,
        NOW.into(),
    )
    .unwrap()
}

async fn admit_at(
    store: &MongoSandboxStore,
    admission: SandboxAdmission,
    observed_at: &str,
) -> Result<SandboxAdmissionResult, SandboxStoreError> {
    store
        .commit_sandbox_admission_observing(admission, || observed_at.to_owned())
        .await
}

async fn exact_claim_authority(
    store: &MongoSandboxStore,
    request: &NativePoolClaimRequest,
) -> bool {
    use layer2_core::sandbox::store::ReconciliationHomeReservation;
    let reservation = store
        .unowned_home_reservation(&SandboxId(request.home.sandbox_id.clone()))
        .await
        .unwrap();
    matches!(reservation, ReconciliationHomeReservation::Present(home) if
        !home.released && home.native_pool.as_ref().is_some_and(|native|
            !native.cleaned && native.request == *request))
}
