use super::*;
use crate::allocation_probe::{deallocation, AllocationProbe};
use crate::hosted::live::{permission_state::PermissionState, retained_json::JsonPools};
use crate::ingress_budget::{AllocationPlan, ClassBounds, IngressClass, IngressOwnershipPolicy};

#[test]
fn isolated_conversation_manifest_covers_cold_process_component_storage() {
    const TEST: &str = "hosted::live::acp::output::component_tests::isolated_conversation_manifest_covers_cold_process_component_storage";
    if deallocation::isolated(TEST) {
        return;
    }
    let root = IngressBudget::process();
    let empty = AllocationPlan::checked("no downstream fixture work", &[]).unwrap();
    let floor = AllocationPlan::checked("generic metadata fixture", &[1]).unwrap();
    let base = ClassBounds::new(root.capacity_bytes(), floor, floor).unwrap();
    let bounds =
        crate::ingress_budget::conversation_bounds(root.capacity_bytes(), 200, empty, empty)
            .unwrap();
    let declared = bounds.metadata_bytes() - base.metadata_bytes();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    for class in [
        IngressClass::Data,
        IngressClass::Transformation,
        IngressClass::Control,
    ] {
        drop(
            policy
                .admit(
                    class,
                    AllocationPlan::checked("resident class lock", &[1]).unwrap(),
                )
                .unwrap(),
        );
    }
    let mut probe = AllocationProbe::new();
    probe.track(|| {
        let raw = memory::process_budget(true).unwrap();
        drop(raw.clone().try_acquire_owned().unwrap());
        let json = JsonPools::process().with_ownership(&policy);
        drop(json.decode(b"null").unwrap());
        drop(PermissionState::new(Some(policy.budget(IngressClass::Data))).unwrap());
        for pool in [
            crate::hosted::live::sign_in_retention::process_pool(),
            crate::hosted::live::observation_retention::process_pool(),
        ] {
            drop(pool.try_acquire_owned().unwrap());
        }
    });
    root.assert_idle();
    assert!(probe.live() > 0, "observe cold process storage");
    eprintln!("component resident={} declared={declared}", probe.live());
    assert!(
        probe.live() <= declared,
        "process component storage outlives work without a resident allowance"
    );
    let resident = probe.live();
    probe.track(|| {
        for _ in 0..16 {
            drop(memory::process_budget(true).unwrap());
            drop(JsonPools::process().with_ownership(&policy));
            drop(PermissionState::new(Some(policy.budget(IngressClass::Data))).unwrap());
        }
    });
    assert_eq!(
        probe.live(),
        resident,
        "process constructors share one fixed set"
    );
    root.assert_idle();
    drop((root, policy));
    assert!(probe.live() > 0, "the process pools retain their storage");
}

#[tokio::test]
async fn admitted_open_refuses_missing_process_metadata_before_allocating_work() {
    use crate::ingress_budget::{AdmissionRefusal, AdmittedError};
    use futures_util::FutureExt;

    let root = IngressBudget::new(128 * 1024 * 1024);
    let floor = AllocationPlan::checked("unprovisioned open floor", &[8 * 1024 * 1024]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), floor, floor)
        .unwrap()
        .with_attachment_limit(1)
        .unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    // Cold root/class tests cover their declared lazy release-lock backing.
    // Isolate new open work from that already admitted metadata on cleanup.
    drop(
        policy
            .admit(
                IngressClass::Data,
                AllocationPlan::checked("initialize release locks", &[1]).unwrap(),
            )
            .unwrap(),
    );
    let attachment = policy.admit_attachment().unwrap();
    let mut settings = super::super::tests::settings(None, false);
    settings.retained_json = true;
    settings.bounded_raw_output = true;
    settings.bounded_permission_state = true;
    settings.shared_runtime_output = true;
    settings.output_json_budget = true;
    let (updates, _) = mpsc::channel(1);
    let socket = Box::new(UnpolledSocket);
    let cwd = "/synthetic/work".to_owned();
    let mut probe = AllocationProbe::new();
    let result = probe.track(|| {
        Bridge::open_admitted(
            socket,
            "agent",
            cwd,
            (settings, None, attachment),
            None,
            None,
            updates,
        )
        .now_or_never()
    });
    assert!(matches!(
        result,
        Some(Err(AdmittedError::Refused(AdmissionRefusal::InvalidPlan {
            phase: "conversation process metadata"
        })))
    ));
    assert_eq!(probe.allocated(), 0);
    root.assert_idle();
}

#[test]
fn conversation_process_storage_charges_and_requires_the_six_pool_layouts() {
    use crate::ingress_budget::{sizing, AdmissionRefusal};

    let root = IngressBudget::new(128 * 1024 * 1024);
    let floor = AllocationPlan::checked("fixture floor", &[1]).unwrap();
    let base = ClassBounds::new(root.capacity_bytes(), floor, floor).unwrap();
    let declared =
        crate::ingress_budget::conversation_bounds(root.capacity_bytes(), 1, floor, floor)
            .unwrap();
    let expected = 6 * sizing::semaphore_storage_bytes().unwrap();
    assert_eq!(declared.metadata_bytes() - base.metadata_bytes(), expected);

    let policy = IngressOwnershipPolicy::new_admitted(root, declared).unwrap();
    assert!(super::super::ingress::components::require(&policy).is_ok());

    let short = AllocationPlan::checked("fixture short process storage", &[expected - 1]).unwrap();
    let short = base
        .with_process_storage(short)
        .unwrap()
        .with_attachment_limit(1)
        .unwrap();
    let root = IngressBudget::new(short.total_bytes());
    let policy = IngressOwnershipPolicy::new_admitted(root, short).unwrap();
    assert!(matches!(
        super::super::ingress::components::require(&policy),
        Err(AdmissionRefusal::InvalidPlan {
            phase: "conversation process metadata"
        })
    ));
}

struct UnpolledSocket;

#[tokio::test]
async fn admitted_open_refuses_a_subscription_from_another_attachment() {
    use crate::hosted::live::subscriptions::AdmittedSubscriptionBinding;
    use crate::ingress_budget::{sizing, AdmissionRefusal, AdmittedError};
    use futures_util::FutureExt;

    let root = IngressBudget::new(128 * 1024 * 1024);
    let empty = AllocationPlan::checked("no downstream fixture work", &[]).unwrap();
    let bounds =
        crate::ingress_budget::conversation_bounds(root.capacity_bytes(), 2, empty, empty)
            .unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    drop(
        policy
            .admit(
                IngressClass::Data,
                AllocationPlan::checked("release locks", &[1]).unwrap(),
            )
            .unwrap(),
    );
    let first = policy.admit_attachment().unwrap();
    let second = policy.admit_attachment().unwrap();
    let source = first
        .policy()
        .admit(
            IngressClass::Data,
            AllocationPlan::checked(
                "synthetic source",
                &[sizing::shared_owner_bytes::<NeverSubscription>()],
            )
            .unwrap(),
        )
        .unwrap()
        .initialize(|| crate::hosted::live::source_ownership::HostedPayload(NeverSubscription));
    let binding = AdmittedSubscriptionBinding::new(
        first.policy(),
        source.into(),
        "synthetic-sandbox",
        &crate::RuntimeHandle("synthetic-runtime".into()),
        &crate::AgentSlot("synthetic-agent".into()),
    )
    .unwrap();
    let mut settings = super::super::tests::settings(None, false);
    settings.retained_json = true;
    settings.bounded_raw_output = true;
    settings.bounded_permission_state = true;
    settings.shared_runtime_output = true;
    settings.output_json_budget = true;
    let (updates, _) = mpsc::channel(1);
    let socket = Box::new(UnpolledSocket);
    let cwd = "/synthetic/work".to_owned();
    let mut probe = AllocationProbe::new();
    let result = probe.track(|| {
        Bridge::open_admitted(
            socket,
            "agent",
            cwd,
            (settings, Some(binding), second),
            None,
            None,
            updates,
        )
        .now_or_never()
    });
    assert!(matches!(
        result,
        Some(Err(AdmittedError::Refused(AdmissionRefusal::InvalidPlan {
            phase: "subscription binding ownership"
        })))
    ));
    assert_eq!(probe.allocated(), 0);
    drop(first);
    root.assert_idle();
}

#[tokio::test]
async fn admitted_open_refuses_a_context_from_another_attachment() {
    use crate::ingress_budget::{AdmissionRefusal, AdmittedError};
    use futures_util::FutureExt;

    let root = IngressBudget::new(128 * 1024 * 1024);
    let empty = AllocationPlan::checked("no downstream fixture work", &[]).unwrap();
    let bounds =
        crate::ingress_budget::conversation_bounds(root.capacity_bytes(), 2, empty, empty)
            .unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root.clone(), bounds).unwrap();
    drop(
        policy
            .admit(
                IngressClass::Data,
                AllocationPlan::checked("release locks", &[1]).unwrap(),
            )
            .unwrap(),
    );
    let first = policy.admit_attachment().unwrap();
    let second = policy.admit_attachment().unwrap();
    let (context, source) =
        crate::hosted::live::managed_context::receipt_admission::tests::binding(first.policy(), 0, None);
    drop(source);
    let mut settings = super::super::tests::settings(None, false);
    settings.context_refresh = Some(context);
    settings.retained_json = true;
    settings.bounded_raw_output = true;
    settings.bounded_permission_state = true;
    settings.shared_runtime_output = true;
    settings.output_json_budget = true;
    let (updates, _) = mpsc::channel(1);
    let socket = Box::new(UnpolledSocket);
    let cwd = "/synthetic/work".to_owned();
    let mut probe = AllocationProbe::new();
    let result = probe.track(|| {
        Bridge::open_admitted(
            socket,
            "agent",
            cwd,
            (settings, None, second),
            None,
            None,
            updates,
        )
        .now_or_never()
    });
    assert!(matches!(
        result,
        Some(Err(AdmittedError::Refused(AdmissionRefusal::InvalidPlan {
            phase: "context binding ownership"
        })))
    ));
    assert_eq!(probe.allocated(), 0);
    drop(first);
    root.assert_idle();
}

struct NeverSubscription;

#[async_trait::async_trait]
impl crate::hosted::live::HostedSubscriptionSource for NeverSubscription {
    async fn credential(
        &self,
        _: &str,
        _: &crate::RuntimeHandle,
        _: &crate::AgentSlot,
        _: bool,
        _: Option<&str>,
    ) -> crate::Result<crate::hosted::live::HostedSubscriptionCredential> {
        panic!("foreign binding cannot invoke its source");
    }
}

impl futures_util::Stream for UnpolledSocket {
    type Item =
        Result<crate::ingress_budget::SharedOwned<Message>, crate::ingress_budget::AdmittedError>;
    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        panic!("missing metadata must refuse before reading the socket")
    }
}

impl futures_util::Sink<crate::ingress_budget::SharedOwned<Message>> for UnpolledSocket {
    type Error = crate::ingress_budget::AdmittedError;
    fn poll_ready(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        panic!("missing metadata must refuse before polling the sink")
    }
    fn start_send(
        self: std::pin::Pin<&mut Self>,
        _: crate::ingress_budget::SharedOwned<Message>,
    ) -> Result<(), Self::Error> {
        panic!("missing metadata must refuse before sending")
    }
    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        panic!("missing metadata must refuse before flushing")
    }
    fn poll_close(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        panic!("missing metadata must refuse before closing")
    }
}
