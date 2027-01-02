use std::sync::Mutex;

use cma_operation_runner::fenced_timeout::{
    create_prepared::{PreparedCreatePort, execute_prepared},
    create_prepared_rules::{PreparedBinding, PreparedParentRuntime, prepared_create_executes},
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use tokio::sync::Notify;

const INITIAL_RUNTIME: PreparedBinding<'static> = PreparedBinding {
    handle: "runtime-a",
    image: "image-a",
    boot: Some("boot-a"),
    generation: Some(1),
    bound_at: "time-a",
};

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Retry,
    Fatal,
    InitialRead,
    HeldRead,
    CustodyLost,
}

#[derive(Default)]
enum InitialLineage {
    #[default]
    Present,
    Absent,
    ReadFailed,
}

#[derive(Default)]
struct RecordingPort {
    calls: Mutex<Vec<&'static str>>,
    first_join: Notify,
    second_join: Notify,
    reverse_completion: bool,
    inspection_fails: bool,
    changed_runtime: bool,
    changed_revision: bool,
    held_read_fails: bool,
    parent_absent: bool,
    initial_lineage: InitialLineage,
    lineage_absent: bool,
}

impl RecordingPort {
    fn record(&self, effect: &'static str) {
        self.calls.lock().unwrap().push(effect);
    }

    fn seen(&self, effect: &str) -> bool {
        self.calls.lock().unwrap().contains(&effect)
    }
}

impl PreparedCreatePort for RecordingPort {
    type Parent = PreparedParentRuntime<'static>;
    type Lineage = &'static str;
    type Inspection = &'static str;
    type Material = &'static str;
    type IssuanceError = ();
    type Receipt = (&'static str, &'static str);
    type Error = Refusal;

    async fn parent(&self) -> Result<Self::Parent, Refusal> {
        let reread = self.seen("runtime-ready");
        let runtime = if reread {
            self.record("reread-parent");
            if !self.reverse_completion {
                self.second_join.notified().await;
            }
            self.record("parent-reread");
            if self.reverse_completion {
                self.second_join.notify_one();
            }
            if self.parent_absent {
                return Err(Refusal::CustodyLost);
            }
            if self.changed_runtime {
                PreparedBinding {
                    bound_at: "time-b",
                    ..INITIAL_RUNTIME
                }
            } else {
                INITIAL_RUNTIME
            }
        } else {
            self.record("read-parent");
            INITIAL_RUNTIME
        };
        Ok(PreparedParentRuntime {
            revision: if reread && self.changed_revision {
                8
            } else {
                7
            },
            runtime: Some(runtime),
        })
    }

    async fn owned(&self, parent: &Self::Parent) -> Result<Option<Self::Lineage>, Refusal> {
        assert_eq!(parent.runtime.unwrap().bound_at, "time-a");
        if self.seen("runtime-ready") {
            self.record("reread-own");
            if self.reverse_completion {
                self.second_join.notified().await;
            }
            self.record("own-reread");
            if !self.reverse_completion {
                self.second_join.notify_one();
            }
            if self.held_read_fails {
                return Err(Refusal::HeldRead);
            }
            if self.lineage_absent {
                return Ok(None);
            }
        } else {
            self.record("read-own");
            return match self.initial_lineage {
                InitialLineage::Present => Ok(Some("lineage")),
                InitialLineage::Absent => Ok(None),
                InitialLineage::ReadFailed => Err(Refusal::InitialRead),
            };
        }
        Ok(Some("lineage"))
    }

    fn missing_preparation(&self) -> Refusal {
        Refusal::Fatal
    }

    fn prepare_inspection(&self, parent: &Self::Parent) -> Result<Self::Inspection, Refusal> {
        self.record("build-inspection");
        Ok(parent.runtime.unwrap().handle)
    }

    async fn inspect(&self, _: &Self::Parent, request: &Self::Inspection) -> Result<(), Refusal> {
        assert_eq!(*request, "runtime-a");
        self.record("inspect");
        if !self.reverse_completion {
            self.first_join.notified().await;
        }
        self.record("inspected");
        if self.reverse_completion {
            self.first_join.notify_one();
        }
        if self.inspection_fails {
            Err(Refusal::Retry)
        } else {
            Ok(())
        }
    }

    async fn mint(&self, _: &Self::Parent) -> Result<Self::Material, ()> {
        self.record("mint");
        if self.reverse_completion {
            self.first_join.notified().await;
        }
        self.record("minted");
        if !self.reverse_completion {
            self.first_join.notify_one();
        }
        Ok("material")
    }

    async fn settle(
        &self,
        inspected: Result<(), Refusal>,
        material: Result<Self::Material, ()>,
    ) -> Result<Self::Material, Refusal> {
        self.record("settle");
        inspected?;
        material.map_err(|()| Refusal::Fatal)
    }

    fn runtime<'a>(&self, parent: &'a Self::Parent) -> PreparedParentRuntime<'a> {
        *parent
    }

    fn retry(&self) -> Refusal {
        Refusal::Retry
    }

    fn confirm_lineage(
        &self,
        _: &Self::Parent,
        _: &Self::Parent,
        lineage: &Self::Lineage,
        held: Option<Self::Lineage>,
    ) -> Result<(), Refusal> {
        self.record("confirm");
        if Some(*lineage) == held {
            Ok(())
        } else {
            Err(Refusal::CustodyLost)
        }
    }

    async fn prepare_resources(
        &self,
        current: Self::Parent,
        lineage: Self::Lineage,
        inspection: &Self::Inspection,
        material: Self::Material,
    ) -> Result<Self::Receipt, Refusal> {
        self.record("prepare");
        assert_eq!(current.runtime.unwrap().handle, *inspection);
        Ok((lineage, material))
    }

    fn runtime_ready(&mut self) {
        self.record("runtime-ready");
    }

    fn resources_confirmed(&mut self) {
        self.record("resources-confirmed");
    }
}

#[tokio::test(start_paused = true)]
async fn requires_initial_lineage_before_provider_or_issuer_work() {
    for (initial_lineage, refusal) in [
        (InitialLineage::Absent, Refusal::Fatal),
        (InitialLineage::ReadFailed, Refusal::InitialRead),
    ] {
        let mut port = RecordingPort {
            initial_lineage,
            ..RecordingPort::default()
        };
        assert_eq!(execute_prepared(&mut port).await, Err(refusal));
        assert_eq!(
            port.calls.into_inner().unwrap(),
            ["read-parent", "read-own"]
        );
    }
}

#[tokio::test(start_paused = true)]
async fn joins_observations_before_dispatch() {
    use std::time::Duration;

    let prefix = [
        "read-parent",
        "read-own",
        "build-inspection",
        "inspect",
        "mint",
        "minted",
        "inspected",
        "settle",
        "runtime-ready",
        "reread-parent",
        "reread-own",
        "own-reread",
        "parent-reread",
    ];
    let mut port = RecordingPort::default();
    let receipt = tokio::time::timeout(Duration::from_secs(1), execute_prepared(&mut port))
        .await
        .expect("each sibling must start before the first future can complete");
    assert_eq!(receipt, Ok(("lineage", "material")));
    let expected = prefix
        .into_iter()
        .chain(["confirm", "prepare", "resources-confirmed"]);
    assert!(port.calls.into_inner().unwrap().into_iter().eq(expected));

    let mut port = RecordingPort {
        reverse_completion: true,
        ..RecordingPort::default()
    };
    let receipt = tokio::time::timeout(Duration::from_secs(1), execute_prepared(&mut port))
        .await
        .unwrap();
    assert_eq!(receipt, Ok(("lineage", "material")));
    assert_eq!(
        port.calls.into_inner().unwrap(),
        [
            "read-parent",
            "read-own",
            "build-inspection",
            "inspect",
            "inspected",
            "mint",
            "minted",
            "settle",
            "runtime-ready",
            "reread-parent",
            "parent-reread",
            "reread-own",
            "own-reread",
            "confirm",
            "prepare",
            "resources-confirmed",
        ],
    );

    for (changed_runtime, changed_revision, held_read_fails, error) in [
        (true, false, true, Refusal::Retry),
        (false, true, true, Refusal::Retry),
        (false, true, false, Refusal::Retry),
        (false, false, true, Refusal::HeldRead),
    ] {
        let mut port = RecordingPort {
            changed_runtime,
            changed_revision,
            held_read_fails,
            ..RecordingPort::default()
        };
        let result = tokio::time::timeout(Duration::from_secs(1), execute_prepared(&mut port))
            .await
            .unwrap();
        assert_eq!(result, Err(error));
        assert_eq!(port.calls.into_inner().unwrap(), prefix);
    }

    let mut port = RecordingPort {
        parent_absent: true,
        held_read_fails: true,
        ..RecordingPort::default()
    };
    let result = tokio::time::timeout(Duration::from_secs(1), execute_prepared(&mut port))
        .await
        .unwrap();
    assert_eq!(result, Err(Refusal::CustodyLost));
    assert_eq!(port.calls.into_inner().unwrap(), prefix);

    let mut port = RecordingPort {
        lineage_absent: true,
        ..RecordingPort::default()
    };
    let result = tokio::time::timeout(Duration::from_secs(1), execute_prepared(&mut port))
        .await
        .unwrap();
    assert_eq!(result, Err(Refusal::CustodyLost));
    let expected = prefix.into_iter().chain(["confirm"]);
    assert!(port.calls.into_inner().unwrap().into_iter().eq(expected));

    let mut port = RecordingPort {
        inspection_fails: true,
        ..RecordingPort::default()
    };
    let result = tokio::time::timeout(Duration::from_secs(1), execute_prepared(&mut port))
        .await
        .unwrap();
    assert_eq!(result, Err(Refusal::Retry));
    assert_eq!(
        port.calls.into_inner().unwrap(),
        [
            "read-parent",
            "read-own",
            "build-inspection",
            "inspect",
            "mint",
            "minted",
            "inspected",
            "settle",
        ],
    );
}

#[test]
fn starts_only_for_executing_prepared_create() {
    assert!(prepared_create_executes(
        MajorOpKind::ClaimPreparedSandbox,
        OpExecPhase::Executing
    ));
    assert!(!prepared_create_executes(
        MajorOpKind::ClaimPreparedSandbox,
        OpExecPhase::FencingRollback
    ));
    assert!(!prepared_create_executes(
        MajorOpKind::ProvisionSandbox,
        OpExecPhase::Executing
    ));
}

#[test]
fn prepared_rollback_needs_a_claim_without_controller_override() {
    use cma_operation_runner::fenced_timeout::{
        ProviderObjectVersion, QuiescenceTarget, create_prepared_rules::prepared_rollback_pin,
    };

    let claim = ProviderObjectVersion {
        uid: "assigned-claim".into(),
        resource_version: "claim-version".into(),
    };
    let exact = QuiescenceTarget::Allocation {
        allocation_id: "allocation".into(),
        claim: Some(claim.clone()),
        controller: None,
    };
    let (allocation, pinned) = prepared_rollback_pin(&exact).unwrap();
    assert_eq!(allocation, "allocation");
    assert_eq!(pinned.uid, "assigned-claim");
    assert_eq!(pinned.resource_version, "claim-version");
    assert_eq!(
        prepared_rollback_pin(&QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: Some(claim.clone()),
            controller: Some(claim),
        }),
        None,
    );
    assert_eq!(
        prepared_rollback_pin(&QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: None,
            controller: None,
        }),
        None,
    );
    assert_eq!(
        prepared_rollback_pin(&QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime".into(),
            boot_id: "boot".into(),
            home_identity: "home".into(),
        }),
        None,
    );
}

#[test]
fn prepared_hierarchy_requires_exactly_one_child() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::prepared_only_child;

    let workspaces = ["admitted-workspace"];
    let agents = ["admitted-agent", "other-agent"];
    assert_eq!(
        prepared_only_child(&workspaces),
        Some(&"admitted-workspace")
    );
    assert_eq!(prepared_only_child(&workspaces[..0]), None);
    assert_eq!(prepared_only_child(&agents[..1]), Some(&"admitted-agent"));
    assert_eq!(prepared_only_child(&agents), None);
}

#[test]
fn resource_receipt_requires_original_conversation_and_output() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::{
        PreparedResources, prepared_resources_match,
    };

    let resources = PreparedResources {
        fence: 5,
        operation: "original-operation",
        agent: "original-agent",
        conversation: "original-conversation",
        commit: "base-commit",
        worktree: "/home/cma/workspace/.worktrees/wt-1",
        branch: "original-branch",
        home: "/home/cma/.cma/agents/original-agent/home",
    };
    assert!(prepared_resources_match(resources, resources, 1));
    assert!(!prepared_resources_match(resources, resources, 0));
    assert!(!prepared_resources_match(
        resources,
        PreparedResources {
            branch: "different-branch",
            ..resources
        },
        1
    ));
    assert!(!prepared_resources_match(
        resources,
        PreparedResources {
            home: "/home/cma/different-home",
            ..resources
        },
        1
    ));
    assert!(!prepared_resources_match(
        resources,
        PreparedResources {
            fence: 4,
            ..resources
        },
        1
    ));
    assert!(!prepared_resources_match(
        resources,
        PreparedResources {
            conversation: "foreign-conversation",
            ..resources
        },
        1
    ));
    for observed in [
        PreparedResources {
            operation: "foreign-operation",
            ..resources
        },
        PreparedResources {
            agent: "foreign-agent",
            ..resources
        },
        PreparedResources {
            commit: "different-commit",
            ..resources
        },
        PreparedResources {
            worktree: "/home/cma/different-worktree",
            ..resources
        },
    ] {
        assert!(!prepared_resources_match(resources, observed, 1));
    }
}

#[test]
fn rollback_matches_the_admitted_claim_version_and_bound_generation() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::{
        PreparedRollbackBinding, PreparedRollbackTarget, prepared_rollback_matches,
    };

    let target = PreparedRollbackTarget {
        kind: MajorOpKind::ClaimPreparedSandbox,
        sandbox: "sandbox-a",
        allocation: "allocation-a",
        claim_uid: "claim-a",
        claim_version: "7",
        generation: 3,
    };
    let observed = PreparedRollbackBinding {
        parent: "sandbox-a",
        allocation: "allocation-a",
        claim_uid: "claim-a",
        claim_version: "7",
        claim_generation: 3,
        runtime_generation: Some(3),
        boot: Some("boot-a"),
    };
    assert!(prepared_rollback_matches(target, observed));
    assert!(!prepared_rollback_matches(
        PreparedRollbackTarget {
            kind: MajorOpKind::ProvisionSandbox,
            ..target
        },
        observed,
    ));
    assert!(!prepared_rollback_matches(
        target,
        PreparedRollbackBinding {
            claim_version: "8",
            ..observed
        }
    ));
    assert!(!prepared_rollback_matches(
        target,
        PreparedRollbackBinding {
            claim_uid: "claim-b",
            ..observed
        }
    ));
    assert!(!prepared_rollback_matches(
        target,
        PreparedRollbackBinding {
            runtime_generation: Some(4),
            ..observed
        }
    ));
    for changed in [
        PreparedRollbackBinding {
            parent: "sandbox-b",
            ..observed
        },
        PreparedRollbackBinding {
            allocation: "allocation-b",
            ..observed
        },
        PreparedRollbackBinding {
            claim_generation: 4,
            ..observed
        },
        PreparedRollbackBinding {
            boot: None,
            ..observed
        },
    ] {
        assert!(!prepared_rollback_matches(target, changed));
    }
}

#[test]
fn prepared_runtime_keeps_the_original_boot_and_ready_workspace() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::{
        PreparedWorkspace, prepared_runtime_matches,
    };

    let workspace = PreparedWorkspace {
        commit: Some("base"),
        setup_ready: true,
        skills_present: true,
        conversation: Some("original-conversation"),
    };
    assert!(prepared_runtime_matches(
        workspace,
        1,
        INITIAL_RUNTIME,
        INITIAL_RUNTIME
    ));
    assert!(!prepared_runtime_matches(
        workspace,
        2,
        INITIAL_RUNTIME,
        INITIAL_RUNTIME
    ));
    assert!(!prepared_runtime_matches(
        workspace,
        1,
        INITIAL_RUNTIME,
        PreparedBinding {
            boot: Some("other-boot"),
            ..INITIAL_RUNTIME
        },
    ));
    assert!(!prepared_runtime_matches(
        workspace,
        1,
        PreparedBinding {
            generation: None,
            ..INITIAL_RUNTIME
        },
        INITIAL_RUNTIME,
    ));
    assert!(!prepared_runtime_matches(
        workspace,
        1,
        INITIAL_RUNTIME,
        PreparedBinding {
            generation: Some(2),
            ..INITIAL_RUNTIME
        },
    ));
    assert!(!prepared_runtime_matches(
        workspace,
        1,
        INITIAL_RUNTIME,
        PreparedBinding {
            image: "other-image",
            ..INITIAL_RUNTIME
        },
    ));
    for changed in [
        PreparedBinding {
            handle: "other-handle",
            ..INITIAL_RUNTIME
        },
        PreparedBinding {
            boot: None,
            ..INITIAL_RUNTIME
        },
    ] {
        assert!(!prepared_runtime_matches(
            workspace,
            1,
            INITIAL_RUNTIME,
            changed
        ));
    }
    for unready in [
        PreparedWorkspace {
            commit: None,
            ..workspace
        },
        PreparedWorkspace {
            setup_ready: false,
            ..workspace
        },
        PreparedWorkspace {
            skills_present: false,
            ..workspace
        },
        PreparedWorkspace {
            conversation: None,
            ..workspace
        },
    ] {
        assert!(!prepared_runtime_matches(
            unready,
            1,
            INITIAL_RUNTIME,
            INITIAL_RUNTIME
        ));
    }
}

#[test]
fn prepared_adoption_requires_original_installation_and_claim() {
    use cma_operation_runner::fenced_timeout::{
        OperationResource,
        create_prepared_rules::{PreparedAdoption, prepared_adoption_matches},
    };
    use cma_sandbox_domain::status::SandboxStatus;

    let prepared = PreparedAdoption {
        resource: &OperationResource::Sandbox,
        kind: MajorOpKind::ClaimPreparedSandbox,
        phase: OpExecPhase::Executing,
        status: SandboxStatus::Provisioning,
        reservation_claimed: true,
        sandbox: "original",
        target: "original",
        reservation: "original",
        installed: Some("installation-a"),
        admitted_installation: Some("installation-a"),
        credential_generation: Some(1),
    };
    assert!(prepared_adoption_matches(prepared));
    assert!(!prepared_adoption_matches(PreparedAdoption {
        reservation: "foreign-original",
        ..prepared
    }));

    assert!(!prepared_adoption_matches(PreparedAdoption {
        installed: None,
        admitted_installation: None,
        ..prepared
    }));
    assert!(!prepared_adoption_matches(PreparedAdoption {
        credential_generation: Some(2),
        ..prepared
    }));
    for refused in [
        PreparedAdoption {
            resource: &OperationResource::Workspace("original".into()),
            ..prepared
        },
        PreparedAdoption {
            kind: MajorOpKind::ProvisionSandbox,
            ..prepared
        },
        PreparedAdoption {
            phase: OpExecPhase::FencingRollback,
            ..prepared
        },
        PreparedAdoption {
            status: SandboxStatus::Active,
            ..prepared
        },
        PreparedAdoption {
            reservation_claimed: false,
            ..prepared
        },
        PreparedAdoption {
            target: "different",
            ..prepared
        },
        PreparedAdoption {
            installed: Some("installation-b"),
            ..prepared
        },
    ] {
        assert!(!prepared_adoption_matches(refused));
    }
}

#[test]
fn failed_issuance_respects_custody_and_terminal_precedence() {
    use cma_operation_runner::fenced_timeout::{
        PhaseBError,
        create_prepared_rules::{prepared_issuance_can_rule, prepared_issuance_disposition},
    };

    let lost = Err::<(), _>(PhaseBError::<u8, u8>::CustodyLost);
    let inspection_retry = Err::<(), _>(PhaseBError::RetryAfter(3));
    assert!(!prepared_issuance_can_rule(&lost));
    assert!(prepared_issuance_can_rule(&inspection_retry));
    assert!(prepared_issuance_can_rule(
        &Ok::<_, PhaseBError<u8, u8>>(())
    ));
    assert_eq!(
        prepared_issuance_disposition(inspection_retry, PhaseBError::Fatal),
        PhaseBError::<u8, u8>::Fatal,
    );
    assert_eq!(
        prepared_issuance_disposition(
            Err::<(), _>(PhaseBError::RetryAfter(3)),
            PhaseBError::RetryAfter(7)
        ),
        PhaseBError::<u8, u8>::RetryAfter(3),
    );
    assert_eq!(
        prepared_issuance_disposition(Ok(()), PhaseBError::RetryAfter(7)),
        PhaseBError::<u8, u8>::RetryAfter(7),
    );
}

#[test]
fn prepared_credential_routing_preserves_inputs_and_custody() {
    use cma_operation_runner::fenced_timeout::{
        PhaseBError,
        create_prepared_rules::{PreparedCredentialSettlement::*, prepared_credential_settlement},
    };

    let route = prepared_credential_settlement::<u32, u16, u64, u8, u8>;
    assert_eq!(route(Ok(12), Ok(Ok(14))), Ready(12, 14));
    assert_eq!(
        route(Err(PhaseBError::RetryAfter(3)), Ok(Ok(14))),
        Refused(PhaseBError::RetryAfter(3)),
    );
    assert_eq!(
        route(Err(PhaseBError::RetryAfter(3)), Err(PhaseBError::Fatal)),
        Refused(PhaseBError::RetryAfter(3)),
    );
    assert_eq!(
        route(Ok(12), Err(PhaseBError::Fatal)),
        Refused(PhaseBError::Fatal),
    );
    assert_eq!(
        route(Err(PhaseBError::CustodyLost), Ok(Err(5))),
        Refused(PhaseBError::CustodyLost),
    );
    assert_eq!(
        route(Err(PhaseBError::RetryAfter(3)), Ok(Err(5))),
        NeedsRuling(Err(PhaseBError::RetryAfter(3)), 5),
    );
    assert_eq!(route(Ok(12), Ok(Err(5))), NeedsRuling(Ok(12), 5));
}

#[test]
fn prepared_checkpoint_refuses_same_name_replacement() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::prepared_member_index;

    let admitted = ("member", "original-uid");
    let replacement = ("member", "other-uid");
    let unrelated = ("another-member", "original-uid");
    assert_eq!(
        prepared_member_index(admitted, &[replacement, admitted]),
        Some(1)
    );
    assert_eq!(
        prepared_member_index(admitted, &[replacement, unrelated]),
        None
    );
    assert_eq!(prepared_member_index(admitted, &[]), None);
}

#[test]
fn rollback_member_requires_the_original_claim_assignment() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::prepared_member_assignment;

    let claim = ("claim", "uid", Some("sandbox"));
    assert_eq!(prepared_member_assignment(claim, claim), Some("sandbox"));
    for receipt in [
        ("another-claim", "uid", Some("sandbox")),
        ("claim", "replacement-uid", Some("sandbox")),
        ("claim", "uid", Some("another-sandbox")),
        ("claim", "uid", None),
    ] {
        assert_eq!(prepared_member_assignment(claim, receipt), None);
    }

    let unassigned = ("claim", "uid", None);
    assert_eq!(prepared_member_assignment(unassigned, claim), None);
    assert_eq!(prepared_member_assignment(unassigned, unassigned), None);
    let empty = ("claim", "uid", Some(""));
    assert_eq!(prepared_member_assignment(empty, empty), Some(""));
}

#[tokio::test]
async fn wakes_agents_only_after_confirmed_publication() {
    use cma_operation_runner::fenced_timeout::{Confirmed, create_prepared::publish_prepared};

    for (write, expected) in [
        (Ok(Confirmed::Applied(())), vec!["write", "wake"]),
        (Ok(Confirmed::Replayed(())), vec!["write", "wake"]),
        (Ok(Confirmed::StaleFence), vec!["write"]),
        (Ok(Confirmed::Superseded), vec!["write"]),
        (Err("outcome unknown"), vec!["write"]),
    ] {
        let effects = Mutex::new(Vec::new());
        let result = publish_prepared(
            async {
                tokio::task::yield_now().await;
                effects.lock().unwrap().push("write");
                write
            },
            async || effects.lock().unwrap().push("wake"),
        )
        .await;
        assert_eq!(result, write);
        assert_eq!(effects.into_inner().unwrap(), expected);
    }
}

#[test]
fn rollback_journal_requires_the_exact_provider_request() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::{
        PreparedJournalClaim, PreparedJournalRequest, prepared_journal_request_matches,
    };
    use cma_sandbox_contract::native_authority::ClaimField::{Absent, Number, Present, Text};

    let request = [Present, Text("original-home"), Number(7)];
    let changed_request = [Present, Text("replacement-home"), Number(7)];
    let reordered_request = [Present, Number(7), Text("original-home")];
    let absent_scope = [Absent, Text("original-home"), Number(7)];
    let receipt = [
        Text("original-home"),
        Text("claim"),
        Text("claim-uid"),
        Text("1"),
        Present,
        Text("member"),
    ];
    let claim = PreparedJournalClaim {
        request: &request,
        recorded: Some(&receipt),
    };
    let expected = PreparedJournalRequest {
        sandbox: "sandbox",
        allocation: "allocation",
        operation: "operation",
        origin_fence: 5,
        generation: 7,
        holder: "writer",
        owner_epoch: 3,
        write_fence: 8,
        action_key: "action",
        runtime: Some("runtime"),
        native_claim: Some(claim),
    };
    let no_claim = PreparedJournalRequest {
        native_claim: None,
        ..expected
    };
    let no_receipt = PreparedJournalRequest {
        native_claim: Some(PreparedJournalClaim {
            recorded: None,
            ..claim
        }),
        ..expected
    };
    for exact in [expected, no_claim, no_receipt] {
        assert!(prepared_journal_request_matches(exact, exact));
    }
    for changed in [
        no_claim,
        no_receipt,
        PreparedJournalRequest {
            origin_fence: 4,
            ..expected
        },
        PreparedJournalRequest {
            write_fence: 9,
            ..expected
        },
        PreparedJournalRequest {
            action_key: "other-action",
            ..expected
        },
        PreparedJournalRequest {
            runtime: None,
            ..expected
        },
    ] {
        assert!(!prepared_journal_request_matches(expected, changed));
    }
    for fields in [
        &changed_request[..],
        &reordered_request,
        &absent_scope,
        &request[..2],
    ] {
        let changed = PreparedJournalRequest {
            native_claim: Some(PreparedJournalClaim {
                request: fields,
                ..claim
            }),
            ..expected
        };
        assert!(!prepared_journal_request_matches(expected, changed));
    }
    for (position, different) in [
        (0, Text("replacement-home")),
        (1, Text("other-claim")),
        (2, Text("replacement-uid")),
        (3, Text("2")),
        (4, Absent),
        (5, Text("other-member")),
    ] {
        let mut changed = [
            Text("original-home"),
            Text("claim"),
            Text("claim-uid"),
            Text("1"),
            Present,
            Text("member"),
        ];
        changed[position] = different;
        let changed = PreparedJournalRequest {
            native_claim: Some(PreparedJournalClaim {
                recorded: Some(&changed),
                ..claim
            }),
            ..expected
        };
        assert!(!prepared_journal_request_matches(expected, changed));
    }
}

#[test]
fn rollback_requires_the_entire_stored_checkpoint() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::{
        PreparedCleanupCheckpoint, PreparedJournalClaim, prepared_cleanup_checkpoint_matches,
    };
    use cma_sandbox_contract::native_authority::ClaimField::{Number, Text};
    use cma_sandbox_contract::native_pool::NativePoolMember;

    let member = |name: &str, uid: &str, pvc: Option<&str>| {
        NativePoolMember::new(name.into(), uid.into(), pvc.map(str::to_owned))
    };
    let requested = [Text("home"), Number(1)];
    let foreign_request = [Text("other-home"), Number(1)];
    let recorded = [Text("claim"), Text("claim-uid"), Number(1)];
    let foreign_record = [Text("claim"), Text("claim-uid"), Number(2)];
    let authority = PreparedJournalClaim {
        request: &requested,
        recorded: Some(&recorded),
    };
    let members = [
        member("admitted", "pod-1", Some("pvc-1")),
        member("other", "pod-2", None),
    ];
    let exact = PreparedCleanupCheckpoint {
        authority,
        members: &members,
    };
    assert!(prepared_cleanup_checkpoint_matches(exact, Some(exact)));
    assert!(!prepared_cleanup_checkpoint_matches(exact, None));

    for changed in [
        PreparedJournalClaim {
            request: &foreign_request,
            ..authority
        },
        PreparedJournalClaim {
            recorded: Some(&foreign_record),
            ..authority
        },
        PreparedJournalClaim {
            recorded: None,
            ..authority
        },
    ] {
        let stored = PreparedCleanupCheckpoint {
            authority: changed,
            ..exact
        };
        assert!(!prepared_cleanup_checkpoint_matches(exact, Some(stored)));
    }

    let changed_pvc = [
        member("admitted", "pod-1", Some("different-pvc")),
        member("other", "pod-2", None),
    ];
    let missing_pvc = [
        member("admitted", "pod-1", None),
        member("other", "pod-2", None),
    ];
    let unexpected_pvc = [
        member("admitted", "pod-1", Some("pvc-1")),
        member("other", "pod-2", Some("unexpected-pvc")),
    ];
    let changed_name = [
        member("replacement", "pod-1", Some("pvc-1")),
        member("other", "pod-2", None),
    ];
    let changed_uid = [
        member("admitted", "different-pod", Some("pvc-1")),
        member("other", "pod-2", None),
    ];
    let reordered = [members[1].clone(), members[0].clone()];
    for changed in [
        &changed_pvc[..],
        &missing_pvc,
        &unexpected_pvc,
        &changed_name,
        &changed_uid,
        &reordered,
        &members[..1],
    ] {
        let stored = PreparedCleanupCheckpoint {
            members: changed,
            ..exact
        };
        assert!(!prepared_cleanup_checkpoint_matches(exact, Some(stored)));
    }
}

#[test]
fn inspection_requires_present_ready_status() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::prepared_inspection_ready;

    assert!(prepared_inspection_ready(Some((true, false))));
    assert!(!prepared_inspection_ready(Some((false, false))));
    assert!(!prepared_inspection_ready(Some((true, true))));
    assert!(!prepared_inspection_ready(Some((false, true))));
    assert!(!prepared_inspection_ready(None));
}

#[test]
fn prepared_create_deadline_is_exclusive() {
    use cma_operation_runner::fenced_timeout::{
        PhaseBAction, PhaseBError, effect_deadline, phase_b_action, phase_b_budget_ms,
    };

    let deadline = effect_deadline(MajorOpKind::ClaimPreparedSandbox, 35_000);
    assert_eq!(deadline, 35_000);
    assert_eq!(phase_b_budget_ms(34_999, deadline), Some(1));
    assert_eq!(phase_b_budget_ms(35_000, deadline), None);
    assert_eq!(
        phase_b_action(
            Some(Ok::<_, PhaseBError<u8, u8>>(41)),
            34_999,
            deadline,
            Some(1)
        ),
        PhaseBAction::Publish(41),
    );
    assert_eq!(
        phase_b_action(
            Some(Ok::<_, PhaseBError<u8, u8>>(41)),
            35_000,
            deadline,
            Some(1)
        ),
        PhaseBAction::Deadline,
    );
    assert_eq!(
        phase_b_action(
            Some(Err::<u8, _>(PhaseBError::<u8, u8>::CustodyLost)),
            35_000,
            deadline,
            Some(1)
        ),
        PhaseBAction::Superseded,
    );
}

#[test]
fn prepared_create_keeps_the_bounded_retry_schedule() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::prepared_retry_delay_ms;

    for (attempt, delay) in [
        (0, 250),
        (1, 500),
        (2, 1_000),
        (3, 2_000),
        (4, 2_000),
        (u32::MAX, 2_000),
    ] {
        assert_eq!(prepared_retry_delay_ms(attempt), delay);
    }
}

#[test]
fn parent_read_distinguishes_absence_and_unavailability() {
    use cma_operation_runner::fenced_timeout::{
        PhaseBError, create_prepared_rules::prepared_parent_read,
    };

    type Read = Result<Option<u8>, u8>;
    for (read, expected) in [
        (Read::Ok(Some(41)), Ok(41)),
        (Read::Ok(None), Err(PhaseBError::CustodyLost)),
        (Read::Err(3), Err(PhaseBError::RetryAfter(250))),
    ] {
        assert_eq!(prepared_parent_read::<_, _, _, ()>(read, 250), expected);
    }
}

#[test]
fn rollback_checkpoint_must_include_the_admitted_member() {
    use cma_operation_runner::fenced_timeout::create_prepared_rules::{
        PreparedCleanupCheckpoint, PreparedJournalClaim, prepared_rollback_checkpoint_matches,
    };
    use cma_sandbox_contract::native_authority::ClaimField::Text;
    use cma_sandbox_contract::native_pool::NativePoolMember;

    let target = NativePoolMember::new("member".into(), "pod".into(), Some("pvc".into()));
    let original = NativePoolMember::new("member".into(), "pod".into(), None);
    let replacement = NativePoolMember::new("member".into(), "other-pod".into(), None);
    let members = [replacement.clone(), original.clone()];
    let first_match = [original, replacement.clone()];
    let wrong = [replacement];
    let request = [Text("home")];
    let exact = PreparedCleanupCheckpoint {
        authority: PreparedJournalClaim {
            request: &request,
            recorded: None,
        },
        members: &members,
    };
    let same_name = PreparedCleanupCheckpoint {
        members: &wrong,
        ..exact
    };
    let first_member_matches = PreparedCleanupCheckpoint {
        members: &first_match,
        ..exact
    };
    assert!(prepared_rollback_checkpoint_matches(
        exact,
        Some(exact),
        &target
    ));
    assert!(!prepared_rollback_checkpoint_matches(
        exact,
        Some(same_name),
        &target
    ));
    assert!(!prepared_rollback_checkpoint_matches(
        same_name,
        Some(same_name),
        &target
    ));
    assert!(prepared_rollback_checkpoint_matches(
        first_member_matches,
        Some(first_member_matches),
        &target
    ));
    assert!(!prepared_rollback_checkpoint_matches(
        exact,
        Some(first_member_matches),
        &target
    ));
    assert!(!prepared_rollback_checkpoint_matches(exact, None, &target));
}
