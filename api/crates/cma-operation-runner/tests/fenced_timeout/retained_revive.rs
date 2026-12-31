use cma_operation_runner::fenced_timeout::revive_rules::{revive_boot_allowed, ReviveBoot};

#[test]
fn only_pause_and_revive_completions_need_forward_write_custody() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        forward_publication, ForwardPublication,
    };
    use cma_sandbox_domain::status::SandboxStatus::{Active, Paused, Pausing, Reviving};

    assert!(matches!(
        forward_publication(Pausing, Paused),
        Some(ForwardPublication::Pause)
    ));
    assert!(matches!(
        forward_publication(Reviving, Active),
        Some(ForwardPublication::Revive)
    ));
    assert!(forward_publication(Pausing, Active).is_none());
    assert!(forward_publication(Reviving, Paused).is_none());
    assert!(forward_publication(Reviving, Reviving).is_none());
}

#[test]
fn revive_keeps_the_exact_successor_boot() {
    let ready = ReviveBoot {
        id: "successor",
        installation_ready: true,
        restore_pending: false,
    };
    assert!(revive_boot_allowed(Some("predecessor"), None, ready));
    assert!(revive_boot_allowed(None, None, ready));
    assert!(revive_boot_allowed(
        Some("predecessor"),
        Some("successor"),
        ready
    ));
    assert!(!revive_boot_allowed(
        Some("successor"),
        Some("successor"),
        ready
    ));
    assert!(!revive_boot_allowed(
        Some("predecessor"),
        Some("foreign"),
        ready
    ));
    assert!(!revive_boot_allowed(
        Some("predecessor"),
        Some("successor"),
        ReviveBoot {
            restore_pending: true,
            ..ready
        },
    ));
    assert!(!revive_boot_allowed(
        None,
        None,
        ReviveBoot {
            installation_ready: false,
            ..ready
        },
    ));
}

use cma_operation_runner::fenced_timeout::revive::{resume_retained, RetainedRevivePort};
use std::sync::Mutex;

#[derive(Default)]
struct RecordResume {
    calls: Mutex<Vec<&'static str>>,
    replay_permit: bool,
    stopped_predecessor: bool,
    dispatch: Option<&'static str>,
    failure: Option<&'static str>,
}

impl RecordResume {
    fn record(&self, step: &'static str) -> Result<(), &'static str> {
        self.calls.lock().unwrap().push(step);
        if self.failure == Some(step) {
            return Err(step);
        }
        Ok(())
    }
}

impl RetainedRevivePort for RecordResume {
    type Target = &'static str;
    type Dispatch = &'static str;
    type Launch = &'static str;
    type Permit = &'static str;
    type Receipt = &'static str;
    type Error = &'static str;

    fn has_resume_permit(&self) -> Result<bool, Self::Error> {
        self.record("qualify permit presence")?;
        Ok(self.replay_permit)
    }

    fn has_stopped_predecessor(&self) -> Result<bool, Self::Error> {
        self.record("qualify stopped predecessor")?;
        Ok(self.stopped_predecessor)
    }

    async fn dispatch(&self) -> Result<Option<Self::Dispatch>, Self::Error> {
        self.record("read persisted dispatch")?;
        Ok(self.dispatch)
    }

    async fn inspect_dispatched(
        &self,
        target: &Self::Target,
        dispatch: &Self::Dispatch,
    ) -> Result<Self::Receipt, Self::Error> {
        self.record("inspect pinned boot")?;
        assert_eq!(*target, "same home and image");
        Ok(*dispatch)
    }

    fn prepare_resume(&self, target: Self::Target) -> Self::Launch {
        self.record("prepare same home and image").unwrap();
        target
    }

    async fn reserve_resume(&self) -> Result<Self::Permit, Self::Error> {
        self.record("reserve or read Resume permit")?;
        Ok("original Resume permit")
    }

    fn check_placement(&self) -> Result<(), Self::Error> {
        self.record("check current placement")
    }

    async fn resume(
        &self,
        target: Self::Launch,
        permit: Self::Permit,
    ) -> Result<Self::Receipt, Self::Error> {
        self.record("resume with exact permit")?;
        assert_eq!(target, "same home and image");
        assert_eq!(permit, "original Resume permit");
        Ok("new boot")
    }

    fn verify_successor(
        &self,
        dispatch: Option<&Self::Dispatch>,
        receipt: Self::Receipt,
    ) -> Result<Self::Receipt, Self::Error> {
        self.record("verify exact successor")?;
        let allowed = revive_boot_allowed(
            Some("old boot"),
            dispatch.copied(),
            ReviveBoot {
                id: receipt,
                installation_ready: true,
                restore_pending: false,
            },
        );
        allowed.then_some(receipt).ok_or("foreign boot")
    }
}

#[tokio::test]
async fn revive_replays_a_dispatched_boot_without_resuming_again() {
    let port = RecordResume {
        replay_permit: true,
        stopped_predecessor: true,
        dispatch: Some("new boot"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Ok("new boot")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "read persisted dispatch",
            "inspect pinned boot",
            "verify exact successor"
        ],
    );

    let port = RecordResume {
        stopped_predecessor: true,
        failure: Some("check current placement"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Err("check current placement")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "qualify stopped predecessor",
            "prepare same home and image",
            "reserve or read Resume permit",
            "check current placement"
        ],
    );

    let port = RecordResume {
        replay_permit: true,
        dispatch: None,
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Ok("new boot")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "read persisted dispatch",
            "prepare same home and image",
            "reserve or read Resume permit",
            "check current placement",
            "resume with exact permit",
            "verify exact successor"
        ],
    );
}

#[tokio::test]
async fn revive_dispatch_reads_fail_before_provider_effects() {
    let port = RecordResume {
        failure: Some("qualify stopped predecessor"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Err("qualify stopped predecessor")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        ["qualify permit presence", "qualify stopped predecessor"]
    );

    let port = RecordResume {
        failure: Some("read persisted dispatch"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Err("read persisted dispatch")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "qualify stopped predecessor",
            "read persisted dispatch"
        ]
    );

    let port = RecordResume {
        dispatch: Some("new boot"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Ok("new boot")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "qualify stopped predecessor",
            "read persisted dispatch",
            "inspect pinned boot",
            "verify exact successor"
        ]
    );
}

use cma_operation_runner::fenced_timeout::{
    revive::{confirm_revive_stop, stop_revive, ReviveRollbackPort, ReviveStopAuthority},
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};

struct RecordStop {
    context: OperationContext,
    calls: Mutex<Vec<&'static str>>,
    resume: Confirmed<Option<&'static str>>,
    fence_confirmed: bool,
    original_stopped: bool,
    replacement_stopped: Mutex<bool>,
    reserve: bool,
    placed: bool,
    stop_confirmed: bool,
}

impl RecordStop {
    fn record(&self, action: &'static str) {
        self.calls.lock().unwrap().push(action);
    }
}

impl ReviveStopAuthority for RecordStop {
    fn rollback_context(&self) -> &OperationContext {
        &self.context
    }
}

impl ReviveRollbackPort for RecordStop {
    type Target = &'static str;
    type Permit = &'static str;
    type Error = &'static str;

    async fn read_resume_permit(&self) -> Result<Confirmed<Option<Self::Permit>>, Self::Error> {
        self.record("read retained Resume permit");
        Ok(self.resume)
    }

    async fn fence_resume(
        &self,
        original: &Self::Target,
        permit: Self::Permit,
    ) -> Result<bool, Self::Error> {
        assert_eq!((*original, permit), ("original", "retained Resume"));
        self.record("fence retained Resume");
        Ok(self.fence_confirmed)
    }

    async fn verify_suspended(&self, target: &Self::Target) -> Result<(), Self::Error> {
        let stopped = if *target == "original" {
            self.record("verify original");
            self.original_stopped
        } else {
            assert_eq!(*target, "replacement");
            self.record("verify replacement");
            *self.replacement_stopped.lock().unwrap()
        };
        if stopped {
            Ok(())
        } else {
            Err("compute absence unconfirmed")
        }
    }

    fn replacement(&self, original: &Self::Target) -> Self::Target {
        assert_eq!(*original, "original");
        self.record("construct exact replacement");
        "replacement"
    }

    async fn reserve_suspend(
        &self,
        replacement: &Self::Target,
    ) -> Result<Option<Self::Permit>, Self::Error> {
        assert_eq!(*replacement, "replacement");
        self.record("reserve rollback Suspend");
        Ok(self.reserve.then_some("replacement Suspend"))
    }

    fn check_rollback_placement(&self) -> Result<bool, Self::Error> {
        self.record("recheck placement");
        Ok(self.placed)
    }

    async fn stop_replacement(
        &self,
        replacement: &Self::Target,
        permit: Self::Permit,
    ) -> Result<(), Self::Error> {
        assert_eq!(
            (*replacement, permit),
            ("replacement", "replacement Suspend")
        );
        self.record("suspend replacement");
        *self.replacement_stopped.lock().unwrap() = self.stop_confirmed;
        Ok(())
    }
}

fn rollback_context() -> OperationContext {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use cma_types::SandboxId;

    let mut lease = ActiveOpLease::successor(
        None,
        "revive-fixture".into(),
        MajorOpKind::ReviveSandbox,
        "member-a".into(),
        1_000,
    )
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    OperationContext {
        sandbox_id: SandboxId("sbx_fixture".into()),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 4,
        runtime_generation: 5,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "sbx_fixture".into(),
            claim: None,
            controller: None,
        },
    }
}

#[tokio::test]
async fn confirmed_revive_stop_borrows_the_exact_target_under_its_port_custody() {
    let port = RecordStop {
        context: rollback_context(),
        calls: Mutex::new(Vec::new()),
        resume: Confirmed::Applied(Some("retained Resume")),
        fence_confirmed: true,
        original_stopped: false,
        replacement_stopped: Mutex::new(true),
        reserve: true,
        placed: true,
        stop_confirmed: true,
    };
    let stop = confirm_revive_stop(&port, "original")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stop.target_for(&port.context), Some(&"replacement"));
    let mut renewed = port.context.clone();
    renewed.lease.lease_until_ms += 1;
    assert_eq!(stop.target_for(&renewed), Some(&"replacement"));
    renewed.owner_epoch = 3;
    assert_eq!(stop.target_for(&renewed), None);
}

#[tokio::test]
async fn revive_rollback_requires_physical_absence() {
    let mut port = RecordStop {
        context: rollback_context(),
        calls: Mutex::new(Vec::new()),
        resume: Confirmed::StaleFence,
        fence_confirmed: true,
        original_stopped: false,
        replacement_stopped: Mutex::new(false),
        reserve: true,
        placed: true,
        stop_confirmed: false,
    };
    assert_eq!(stop_revive(&port, "original").await, Ok(None));
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        ["read retained Resume permit"],
    );

    port.resume = Confirmed::Replayed(None);
    assert_eq!(
        stop_revive(&port, "original").await,
        Err("compute absence unconfirmed"),
    );
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        ["read retained Resume permit", "verify original"],
    );
    port.original_stopped = true;
    assert_eq!(stop_revive(&port, "original").await, Ok(Some("original")));
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        ["read retained Resume permit", "verify original"],
    );

    port.resume = Confirmed::Replayed(Some("retained Resume"));
    port.original_stopped = false;
    port.placed = false;
    assert_eq!(stop_revive(&port, "original").await, Ok(None));
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        [
            "read retained Resume permit",
            "fence retained Resume",
            "verify original",
            "construct exact replacement",
            "verify replacement",
            "reserve rollback Suspend",
            "recheck placement",
        ],
    );

    port.placed = true;
    assert_eq!(
        stop_revive(&port, "original").await,
        Err("compute absence unconfirmed"),
    );
    assert_eq!(
        &std::mem::take(&mut *port.calls.lock().unwrap())[6..],
        [
            "recheck placement",
            "suspend replacement",
            "verify replacement"
        ],
    );

    port.stop_confirmed = true;
    assert_eq!(
        stop_revive(&port, "original").await,
        Ok(Some("replacement"))
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "read retained Resume permit",
            "fence retained Resume",
            "verify original",
            "construct exact replacement",
            "verify replacement",
            "reserve rollback Suspend",
            "recheck placement",
            "suspend replacement",
            "verify replacement",
        ],
    );
}

#[tokio::test]
async fn revive_rollback_refuses_before_later_provider_effects() {
    let mut port = RecordStop {
        context: rollback_context(),
        calls: Mutex::new(Vec::new()),
        resume: Confirmed::Applied(Some("retained Resume")),
        fence_confirmed: false,
        original_stopped: false,
        replacement_stopped: Mutex::new(false),
        reserve: false,
        placed: true,
        stop_confirmed: false,
    };
    assert_eq!(stop_revive(&port, "original").await, Ok(None));
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        ["read retained Resume permit", "fence retained Resume"],
    );

    port.fence_confirmed = true;
    assert_eq!(stop_revive(&port, "original").await, Ok(None));
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        [
            "read retained Resume permit",
            "fence retained Resume",
            "verify original",
            "construct exact replacement",
            "verify replacement",
            "reserve rollback Suspend",
        ],
    );

    *port.replacement_stopped.lock().unwrap() = true;
    assert_eq!(stop_revive(&port, "original").await, Ok(Some("replacement")));
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "read retained Resume permit",
            "fence retained Resume",
            "verify original",
            "construct exact replacement",
            "verify replacement",
        ],
    );
}

#[test]
fn revive_rollback_checks_the_actual_generation_and_restore() {
    use cma_operation_runner::fenced_timeout::{
        revive_rules::{revive_rollback_claim, ReviveRollbackClaim},
        OperationResource,
    };
    use cma_sandbox_domain::{
        lease::{MajorOpKind, OpExecPhase},
        status::SandboxStatus,
    };
    let claim = ReviveRollbackClaim {
        resource: &OperationResource::Sandbox,
        claimed_sandbox: "sbx_revive",
        observed_sandbox: "sbx_revive",
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::FencingRollback,
        status: SandboxStatus::Reviving,
        generation: 8,
        high_water: 8,
        operation: "revive-1",
        restore: None,
    };
    assert!(!revive_rollback_claim(ReviveRollbackClaim {
        generation: 7,
        ..claim
    }));
    assert!(!revive_rollback_claim(ReviveRollbackClaim {
        restore: Some(("older", false)),
        ..claim
    }));
    assert!(!revive_rollback_claim(ReviveRollbackClaim {
        restore: Some(("revive-1", true)),
        ..claim
    }));
    assert!(revive_rollback_claim(ReviveRollbackClaim {
        restore: Some(("older", true)),
        ..claim
    }));
    assert!(revive_rollback_claim(claim));
}

#[tokio::test]
async fn revive_sends_only_the_confirmed_reopen() {
    use cma_operation_runner::fenced_timeout::revive::dispatch_revive_reopen;

    for confirmation in [
        Ok(Confirmed::Applied(())),
        Ok(Confirmed::Replayed(())),
        Ok(Confirmed::StaleFence),
        Ok(Confirmed::Superseded),
        Err("store unavailable"),
    ] {
        for receiver in [Ok("exact receipt"), Err("receiver lost")] {
            let calls = Mutex::new(Vec::new());
            let batch = ("replacement boot", ["original conversation"], ["tombstone"]);
            let result = dispatch_revive_reopen(
                batch,
                async |pin| {
                    assert_eq!(*pin, batch);
                    tokio::task::yield_now().await;
                    calls.lock().unwrap().push("finish durable dispatch");
                    confirmation
                },
                async |request| {
                    assert_eq!(request, batch);
                    assert_eq!(*calls.lock().unwrap(), ["finish durable dispatch"]);
                    calls.lock().unwrap().push("check and send to receiver");
                    receiver
                },
            )
            .await;
            let calls = calls.into_inner().unwrap();
            match confirmation {
                Ok(Confirmed::Applied(()) | Confirmed::Replayed(())) => {
                    assert_eq!(result, receiver.map(Some));
                    assert_eq!(
                        calls,
                        ["finish durable dispatch", "check and send to receiver"]
                    );
                }
                Ok(Confirmed::StaleFence | Confirmed::Superseded) => {
                    assert_eq!(result, Ok(None));
                    assert_eq!(calls, ["finish durable dispatch"]);
                }
                Err(error) => {
                    assert_eq!(result, Err(error));
                    assert_eq!(calls, ["finish durable dispatch"]);
                }
            }
        }
    }
}

#[tokio::test]
async fn revive_checks_followup_after_confirmed_publication() {
    use cma_operation_runner::fenced_timeout::revive::publish_revive_reopen;

    for (observation, follows) in [
        (Ok((Confirmed::Applied(()), Some(true))), true),
        (Ok((Confirmed::Applied(()), Some(false))), false),
        (Ok((Confirmed::Replayed(()), None)), true),
        (Ok((Confirmed::StaleFence, Some(true))), false),
        (Ok((Confirmed::Superseded, None)), false),
        (Err("publication failed"), false),
    ] {
        let calls = Mutex::new(Vec::new());
        let result = publish_revive_reopen(
            async {
                tokio::task::yield_now().await;
                calls.lock().unwrap().push("finish publication");
                observation
            },
            async || {
                assert_eq!(*calls.lock().unwrap(), ["finish publication"]);
                calls.lock().unwrap().push("check committed update");
            },
        )
        .await;
        assert_eq!(result, observation.map(|(confirmed, _)| confirmed));
        let expected: &[&str] = if follows {
            &["finish publication", "check committed update"]
        } else {
            &["finish publication"]
        };
        assert_eq!(calls.into_inner().unwrap(), expected);
    }
}

#[test]
fn revive_replay_requires_exact_inspected_runtime() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_inspection_matches, ReviveInspection,
    };

    let exact = ReviveInspection {
        handle: "retained",
        sandbox: "sbx_revive",
        generation: 8,
        running: true,
    };
    assert!(revive_inspection_matches(
        "retained",
        "retained",
        "sbx_revive",
        8,
        exact
    ));
    assert!(!revive_inspection_matches(
        "retained",
        "other",
        "sbx_revive",
        8,
        exact
    ));
    assert!(!revive_inspection_matches(
        "other",
        "retained",
        "sbx_revive",
        8,
        exact
    ));
    assert!(!revive_inspection_matches(
        "retained", "retained", "other", 8, exact
    ));
    assert!(!revive_inspection_matches(
        "retained",
        "retained",
        "sbx_revive",
        7,
        exact
    ));
    assert!(!revive_inspection_matches(
        "retained",
        "retained",
        "sbx_revive",
        8,
        ReviveInspection {
            running: false,
            ..exact
        },
    ));
}

#[test]
fn rollback_publication_rechecks_the_exact_retained_parent() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_rollback_publication, ReviveRollbackBinding, ReviveRollbackParent,
        ReviveRollbackPublication::{AdvanceSource, KeepSource},
        ReviveRollbackSource,
    };
    use cma_sandbox_domain::status::SandboxStatus;

    let binding = ReviveRollbackBinding {
        runtime_id: "original-runtime",
        image: "image:original",
        boot: Some("original-boot"),
        generation: Some(7),
        bound_at: "2030-01-01T00:00:00Z",
    };
    let parent = ReviveRollbackParent {
        status: SandboxStatus::Reviving,
        runtime_bound: false,
        updated_at: Some(20),
        binding: Some(binding),
        home: Some("original-home"),
    };
    let source = ReviveRollbackSource {
        binding,
        home: "original-home",
        stopped_generation: 7,
        attempt_generation: 9,
    };

    assert_eq!(
        revive_rollback_publication(parent, source, Some(20)),
        Some(KeepSource)
    );
    let replacement = ReviveRollbackSource {
        stopped_generation: 9,
        ..source
    };
    assert_eq!(
        revive_rollback_publication(parent, replacement, Some(20)),
        Some(AdvanceSource(9))
    );
    let foreign = ReviveRollbackSource {
        stopped_generation: 8,
        ..source
    };
    assert_eq!(revive_rollback_publication(parent, foreign, Some(21)), None);
    assert_eq!(revive_rollback_publication(parent, source, Some(19)), None);
    assert_eq!(revive_rollback_publication(parent, source, None), None);

    for different in [
        ReviveRollbackBinding {
            runtime_id: "other-runtime",
            ..binding
        },
        ReviveRollbackBinding {
            image: "image:other",
            ..binding
        },
        ReviveRollbackBinding {
            boot: None,
            ..binding
        },
        ReviveRollbackBinding {
            generation: Some(6),
            ..binding
        },
        ReviveRollbackBinding {
            bound_at: "2030-01-01T00:00:01Z",
            ..binding
        },
    ] {
        let changed = ReviveRollbackParent {
            binding: Some(different),
            ..parent
        };
        assert_eq!(revive_rollback_publication(changed, source, Some(20)), None);
    }
    for changed in [
        ReviveRollbackParent {
            status: SandboxStatus::Retiring,
            ..parent
        },
        ReviveRollbackParent {
            runtime_bound: true,
            ..parent
        },
        ReviveRollbackParent {
            updated_at: None,
            ..parent
        },
        ReviveRollbackParent {
            binding: None,
            ..parent
        },
        ReviveRollbackParent {
            home: Some("other-home"),
            ..parent
        },
    ] {
        assert_eq!(revive_rollback_publication(changed, source, Some(20)), None);
    }
}
