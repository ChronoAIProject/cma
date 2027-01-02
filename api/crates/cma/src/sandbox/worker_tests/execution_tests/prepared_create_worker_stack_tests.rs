//! Production stack witness for the prepared Create claim guard on Tokio
//! workers with a requested stack of 2 MiB.
//!
//! `native_prepared_claim_guard_retains_exact_authority_and_workspace_proof`
//! refuses three mismatched prepared lineages through
//! `execute_prepared_create_in_fixture_scope`. Here each mismatch is staged in
//! its own database and claimed by a production-composed worker through the
//! body of the Sandbox scheduler's sweep task, `run_due_in`, polled as a task
//! of the measured workers. `RetainedSandboxEffects::create` takes
//! `CreatePath::Prepared` into `execute_prepared_create`, whose
//! `read_owned_prepared_create` guard refuses in Phase B. The numbered
//! dispatcher then records R1 with `EffectRefused` and leaves the rollback to
//! the next sweep, before any mint, provider or Workspace call. Fixtures and
//! readback run on the large-stack setup runtime.
use layer2_core::profiles::PublicValueTestScanner;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::diagnostic_context::DiagnosticContext;
use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxStoreError};
use layer2_core::sandbox::{Sandbox, SandboxOrigin};
use layer2_core::{SandboxProfileId, SubjectId};
use layer3_adapter::hosted::InMemoryHostedBackend;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::RuntimeHandle;
use mongodb::bson::{doc, Document};
use tracing::Instrument as _;

use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::dependency_test_support::worker_stack::{
    on_workers, record_environment, setup_runtime, Capture, Site, Workers, TWO_MIB,
};
use crate::sandbox::credential::tests::RoutedCredentialProvider;
use crate::sandbox::funding::NoopFundingAdapter;
use crate::sandbox::native_image_update::NativeImageUpdate;
use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::worker::{SandboxReceiverCustody, SandboxWorker, SandboxWorkerConfig};
use crate::sandbox::worker_tests::harness::Harness;
use crate::sandbox::worker_tests::{runtime_image, ActionLog};
use crate::store::{DefaultProfileSpec, MongoProfileStore, MongoSandboxStore};

const SETUP_STACK: usize = 64 * 1024 * 1024;
const MEMBER: &str = "fixture-member";
const COMPLETED: &str = "Sandbox operation dispatch completed";

/// The three lineage mismatches of the selector.
#[derive(Clone, Copy)]
enum Mismatch {
    Owner,
    Origin,
    Profile,
}

impl Mismatch {
    const ALL: [Self; 3] = [Self::Owner, Self::Origin, Self::Profile];

    fn label(self) -> &'static str {
        match self {
            Self::Owner => "prepared-owner",
            Self::Origin => "prepared-origin",
            Self::Profile => "prepared-profile",
        }
    }

    fn apply(self, parent: &Sandbox) -> Sandbox {
        let mut mismatch = parent.clone();
        match self {
            Self::Owner => mismatch.owner = SubjectId::new("different-owner"),
            Self::Origin => {
                mismatch.origin = SandboxOrigin::Lifecycle {
                    operation_id: "different-create".into(),
                }
            }
            Self::Profile => mismatch.profile.id = SandboxProfileId::generate(),
        }
        mismatch
    }
}

/// The selector's Create receiver custody: the exact bound prepared runtime
/// of the executing Create, acknowledged for the claim's member and epoch.
struct PreparedCreateReceiver(Arc<MongoSandboxStore>);

#[async_trait::async_trait]
impl SandboxReceiverCustody for PreparedCreateReceiver {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        if scope.member_instance_id != claim.lease.owner_member {
            return Ok(None);
        }
        let Some(parent) = self.0.read_executing_create(claim).await? else {
            return Ok(None);
        };
        let Some(binding) = parent.runtime.as_ref() else {
            return Ok(None);
        };
        let Some(boot_id) = binding.boot_id.as_ref().filter(|_| binding.valid_boot_id()) else {
            return Ok(None);
        };
        let Some(home) = parent.lifecycle.home.and_then(|home| home.attachment()) else {
            return Ok(None);
        };
        if binding.provision_generation != Some(claim.runtime_generation) {
            return Ok(None);
        }
        let home_identity = home
            .identity()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let owner = SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: RuntimeIdentity {
                sandbox_id: parent.id.to_string(),
                generation: claim.runtime_generation,
                home_identity,
                boot_id: boot_id.clone(),
            },
            instance_id: claim.lease.owner_member.clone(),
            epoch: claim.owner_epoch,
        };
        Ok(Some(SandboxOperationAuthority::Receiver(
            ConfirmedSandboxReceiver {
                handle: RuntimeHandle::new(&binding.runtime_id),
                acknowledgement: SandboxOwnerAcknowledgement { owner },
                valid_until: tokio::time::Instant::now() + Duration::from_secs(1),
                lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
            },
        )))
    }
}

/// Runs `build`'s future on a large-stack thread against the setup runtime,
/// so fixture futures need not be `Send` and never run on a measured worker.
fn on_setup<T, F>(setup: &tokio::runtime::Runtime, build: impl FnOnce() -> F + Send + 'static) -> T
where
    T: Send + 'static,
    F: Future<Output = T>,
{
    let handle = setup.handle().clone();
    std::thread::Builder::new()
        .name("worker-stack-fixture-thread".into())
        .stack_size(SETUP_STACK)
        .spawn(move || handle.block_on(build()))
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// The body of the Sandbox scheduler's sweep task: `SandboxScheduler` spawns
/// a `sandbox_scheduler` diagnostic scope around the boxed
/// `RoutedSweep::run_due`, which takes foreground priority and awaits the
/// routed `run_due_in`. Only the witness span is added around it.
fn scheduled_sweep(
    worker: Arc<SandboxWorker>,
    label: &'static str,
) -> BoxFuture<'static, Result<usize, SandboxStoreError>> {
    let routing = DispatchRouting::fixture();
    let sweep: BoxFuture<'static, Result<usize, SandboxStoreError>> = Box::pin(async move {
        let _priority = crate::background::shared().foreground();
        worker.run_due_in(SystemTime::now(), &routing).await
    });
    Box::pin(
        DiagnosticContext::background("sandbox_scheduler")
            .scope(sweep)
            .instrument(tracing::info_span!("worker-stack", witness = label)),
    )
}

/// The one marker with `message` and `pairs` emitted inside the production
/// entry labelled `label`.
fn labelled(
    capture: &Capture,
    label: &str,
    message: &str,
    pairs: &[(&str, &str)],
) -> (String, Site) {
    let mut found: Vec<_> = capture
        .matching(message, pairs)
        .into_iter()
        .filter(|marker| marker.label.as_deref() == Some(label))
        .collect();
    assert_eq!(found.len(), 1, "{label}: `{message}` {pairs:?} {found:?}");
    let marker = found.remove(0);
    eprintln!("worker-stack marker {label}: {marker:?}");
    (format!("{label}: {message}"), marker.site)
}

/// The selector's database, with its seeded default profiles and fixture
/// admission routing.
async fn create_store() -> (MongoSandboxStore, mongodb::Database) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_b2_stack_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let profiles = MongoProfileStore::open(&client, &name).await.unwrap();
    profiles
        .seed_default_profiles(
            &DefaultProfileSpec {
                cpu_millis: 1_000,
                memory_mib: 1_024,
                agent_model: "fixture-model".into(),
                agent_effort: ThinkingEffort::High,
            },
            ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8_000,
                min_memory_mib: 128,
                max_memory_mib: 16_384,
            },
            &PublicValueTestScanner([]),
        )
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    (store, database)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_engine_refuses_changed_retained_lineage() {
    use crate::sandbox::worker::fenced_timeout::PhaseBError;
    use crate::sandbox::worker::native_create::confirm_retained_lineage;

    let (store, database) = create_store().await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let parent = store
        .claimed_prepared_create_fixture(harness.create().await)
        .await;
    let expected = store.read_owned_prepared_create(&parent).await.unwrap().unwrap();
    let mut held = expected.clone();
    assert!(confirm_retained_lineage(&parent, &parent, &expected, Some(&held)).is_ok());
    assert!(matches!(
        confirm_retained_lineage(&parent, &parent, &expected, None),
        Err(PhaseBError::CustodyLost)
    ));
    held.ownership_operation.push_str("-foreign");
    assert!(matches!(
        confirm_retained_lineage(&parent, &parent, &expected, Some(&held)),
        Err(PhaseBError::CustodyLost)
    ));
    let mut current = parent.clone();
    current.lifecycle.home.as_mut().unwrap().released = true;
    assert!(matches!(
        confirm_retained_lineage(&parent, &current, &expected, Some(&expected)),
        Err(PhaseBError::CustodyLost)
    ));
    database.drop().await.unwrap();
}

struct GuardFixture {
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    provider: RoutedCredentialProvider,
    actions: ActionLog,
    backend: InMemoryHostedBackend,
    worker: Arc<SandboxWorker>,
    ctx: OperationContext,
}

/// The selector's claimed prepared Create with one mismatched lineage,
/// admitted for a worker composed as in `sandbox/composition.rs`.
async fn guarded_create(mismatch: Mismatch, engine_enabled: bool) -> GuardFixture {
    let (store, database) = create_store().await;
    let store = Arc::new(store);
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let provider = RoutedCredentialProvider::new(custody.clone()).await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let parent = store
        .claimed_prepared_create_fixture(harness.create().await)
        .await;
    let receipt = store
        .read_owned_prepared_create(&parent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.reserved.home, parent.lifecycle.home);
    assert!(receipt.reserved.workspaces[0].is_ready());
    let worker = SandboxWorker::new(
        harness.worker_dependencies(
            store.clone(),
            harness.adapter.clone(),
            harness.credentials.clone(),
        ),
        SandboxWorkerConfig::new(MEMBER, "test", runtime_image(), harness.policy.clone())
            .with_prepared_create_engine(engine_enabled),
    );
    worker
        .install_scoped_operations(
            store.clone(),
            PreparedCreateReceiver(store.clone()),
            RetainedSandboxEffects {
                worker: Arc::downgrade(&worker),
                store: store.clone(),
                managed_credentials: Some(provider.controller.clone()),
                credential_store: custody.clone(),
                image_update: NativeImageUpdate::new(
                    store.clone(),
                    harness.adapter.clone(),
                    Arc::new(NoopFundingAdapter),
                    harness.credentials.clone(),
                    custody,
                    "test".into(),
                ),
            },
        )
        .unwrap();
    let mismatched = mismatch.apply(&parent);
    let ctx = store
        .stage_prepared_create_fixture(&parent, &layer2_core::now_rfc3339(), true)
        .await;
    assert_eq!(ctx.lease.owner_member, MEMBER);
    assert!(store
        .read_owned_prepared_create(&mismatched)
        .await
        .unwrap()
        .is_none());
    let SandboxOrigin::Lifecycle { operation_id } = &mismatched.origin else {
        panic!("expected a Lifecycle origin in the mismatch fixture");
    };
    let admission = SandboxAdmission::new(
        mismatched.clone(),
        SandboxAdmissionName::Allocate(mismatched.name.clone()),
        1,
        mismatched.created_at.clone(),
    )
    .unwrap();
    assert_eq!(
        database
            .collection::<Document>("sandboxes")
            .update_one(
                doc! {"_id": parent.id.as_str()},
                doc! {"$set": {
                    "owner": mismatched.owner.as_str(),
                    "origin_operation_id": operation_id,
                    "admission_fingerprint": admission.admission_fingerprint,
                    "record": mongodb::bson::serialize_to_document(&mismatched).unwrap(),
                }},
            )
            .await
            .unwrap()
            .matched_count,
        1,
    );
    assert!(store.read_executing_create(&ctx).await.unwrap().is_some());
    GuardFixture {
        database,
        store,
        provider,
        actions: harness.actions.clone(),
        backend: harness.backend.clone(),
        worker,
        ctx,
    }
}

/// The selector's refusal effects, plus the R1 marker the dispatcher records
/// for a Phase B refusal: no mint, Workspace action or provider request, and
/// the same Create fenced with `EffectRefused` awaiting rollback.
async fn refused(fixture: GuardFixture) {
    let GuardFixture {
        database,
        store,
        provider,
        actions,
        backend,
        worker: _,
        ctx,
    } = fixture;
    assert!(provider.mint_requests().is_empty());
    assert!(actions.snapshot().is_empty());
    assert!(backend.requests().await.is_empty());
    let id = &ctx.sandbox_id;
    let fenced = store
        .read_admitted_sandbox_operation(id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fenced.lease.op_id, ctx.lease.op_id);
    assert_eq!(fenced.lease.op_kind, ctx.lease.op_kind);
    assert_eq!(fenced.lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(
        fenced.lease.originating_fence(),
        ctx.lease.originating_fence()
    );
    let row = database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "provisioning");
    assert_eq!(row.get_str("op_rollback_cause").unwrap(), "effect_refused");
    database.drop().await.unwrap();
}

/// For each mismatch, the scheduler sweep claims the executing
/// prepared Create and the claim guard refuses it in Phase B.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn native_prepared_claim_guard_refuses_in_phase_b_on_two_mib_workers() {
    assert_prepared_claim_guard_worker_stack(false);
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn prepared_engine_claim_guard_refuses_in_phase_b_on_two_mib_workers() {
    assert_prepared_claim_guard_worker_stack(true);
}

fn assert_prepared_claim_guard_worker_stack(engine_enabled: bool) {
    record_environment("prepared-claim-guard");
    let setup = setup_runtime();
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let mut sites = Vec::new();
    for mismatch in Mismatch::ALL {
        let label = mismatch.label();
        let fixture = on_setup(&setup, move || guarded_create(mismatch, engine_enabled));
        let action = fixture.ctx.quiescence_key().to_string();
        let sweep = scheduled_sweep(fixture.worker.clone(), label);
        let (swept, entry) = on_workers(&workers, label, sweep);
        assert_eq!(swept.unwrap(), 1, "{label}");
        sites.push(entry);
        sites.push(labelled(
            &capture,
            label,
            "Rollback fence confirmed",
            &[("action_key", action.as_str()), ("cause", "EffectRefused")],
        ));
        sites.push(labelled(
            &capture,
            label,
            "Rollback awaits quiescence",
            &[("action_key", action.as_str())],
        ));
        sites.push(labelled(
            &capture,
            label,
            COMPLETED,
            &[
                ("operation", "ClaimPreparedSandbox"),
                ("outcome", "Some(AwaitingQuiescence)"),
            ],
        ));
        on_setup(&setup, move || refused(fixture));
    }
    workers.verify(sites);
}
