use cma_operation_runner::receiver::confirmation::{
    confirm_receiver, owner_token, refresh_receiver, ReceiverConfirmationPort, ReceiverGrant,
};
use cma_operation_runner::receiver::targets::ReceiverTarget;
use cma_runtime_wire::{
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxTransportOwner, OWNER_PROTOCOL_VERSION, SANDBOX_RECEIVER_LEASE_MS,
    },
    runtime::RuntimeHandle,
    wire::v4::RuntimeIdentity,
};
use cma_sandbox_domain::{ownership::PROTOCOL_VERSION, placement::WorkScope};
use cma_types::{sandbox_shard_id, SandboxId};
use std::{collections::VecDeque, future::pending, sync::Mutex, time::Duration};
use tokio::time::Instant;

struct Recorder {
    grant: ReceiverGrant,
    matches: bool,
    challenge_boot_differs: bool,
    acknowledgement_epoch_differs: bool,
    pending_operation: Option<&'static str>,
    extension: Option<Instant>,
    readback_delay: Duration,
    readbacks: Mutex<VecDeque<Option<Instant>>>,
    calls: Mutex<Vec<&'static str>>,
}

impl<'request> ReceiverConfirmationPort<&'request SandboxId> for Recorder {
    type Error = &'static str;

    fn sandbox_id<'a>(&self, request: &'a &'request SandboxId) -> &'a SandboxId {
        request
    }

    async fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: &'request SandboxId,
    ) -> Result<Option<ReceiverGrant>, Self::Error> {
        self.calls.lock().unwrap().push("reserve");
        assert_eq!(scope.member_instance_id, "manager");
        assert_eq!(request.as_str(), "sandbox");
        Ok(Some(self.grant.clone()))
    }

    fn grant_matches(&self, _: &WorkScope<'_>, _: &SandboxId, grant: &ReceiverGrant) -> bool {
        self.calls.lock().unwrap().push("qualify");
        assert_eq!(grant.target.epoch, 7);
        self.matches
    }

    fn custody_timeout(&self) -> Self::Error {
        "deadline"
    }

    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
    ) -> Result<SandboxOwnerChallenge, Self::Error> {
        self.calls.lock().unwrap().push("challenge");
        assert_eq!(handle.as_str(), "handle");
        assert_eq!(*owner, self.grant.target.owner());
        if self.pending_operation == Some("challenge") {
            return pending().await;
        }
        let mut owner = owner.clone();
        if self.challenge_boot_differs {
            owner.runtime.boot_id = "another-boot".into();
        }
        Ok(SandboxOwnerChallenge {
            owner,
            nonce: "nonce-from-runtime".into(),
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        })
    }

    async fn readback_grant(
        &self,
        _: &WorkScope<'_>,
        _: &'request SandboxId,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, Self::Error> {
        self.calls.lock().unwrap().push("readback");
        assert_eq!(grant.target.owner(), self.grant.target.owner());
        assert_eq!(grant.target.handle, self.grant.target.handle);
        assert_eq!(grant.until, self.grant.until);
        assert_eq!(grant.write_fence, self.grant.write_fence);
        if !self.readback_delay.is_zero() {
            tokio::time::sleep(self.readback_delay).await;
        }
        Ok(self.readbacks.lock().unwrap().pop_front().unwrap())
    }

    async fn extend_grant(
        &self,
        _: &WorkScope<'_>,
        _: &'request SandboxId,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, Self::Error> {
        self.calls.lock().unwrap().push("extend");
        assert_eq!(grant.target.owner(), self.grant.target.owner());
        assert_eq!(grant.target.handle, self.grant.target.handle);
        assert_eq!(grant.until, self.grant.until);
        assert_eq!(grant.write_fence, self.grant.write_fence);
        Ok(self.extension)
    }

    async fn acknowledge(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, Self::Error> {
        self.calls.lock().unwrap().push("acknowledge");
        assert_eq!(handle.as_str(), "handle");
        assert_eq!(confirmation.owner, self.grant.target.owner());
        assert_eq!(confirmation.nonce, "nonce-from-runtime");
        if self.pending_operation == Some("acknowledge") {
            return pending().await;
        }
        let mut owner = confirmation.owner.clone();
        if self.acknowledgement_epoch_differs {
            owner.epoch += 1;
        }
        Ok(SandboxOwnerAcknowledgement { owner })
    }
}

#[tokio::test(start_paused = true)]
async fn takeover_confirmation_reads_the_grant_on_both_sides_of_the_exact_acknowledgement() {
    let sandbox = SandboxId("sandbox".into());
    let buckets = [sandbox_shard_id(sandbox.as_str())];
    let scope = WorkScope {
        member_instance_id: "manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 3,
    };
    let started = Instant::now();
    let receiver_until = started + Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS);
    let sufficient_until = receiver_until + Duration::from_nanos(1);
    let grant = ReceiverGrant {
        target: ReceiverTarget {
            handle: RuntimeHandle::new("handle"),
            runtime: RuntimeIdentity {
                sandbox_id: sandbox.0.clone(),
                generation: 9,
                boot_id: "boot".into(),
                home_identity: "home".into(),
            },
            member: "manager".into(),
            epoch: 7,
        },
        write_fence: 19,
        until: sufficient_until,
    };
    let wire_owner = grant.target.owner();
    let token = owner_token(&wire_owner);
    assert_eq!(token.protocol, OWNER_PROTOCOL_VERSION);
    assert_eq!((token.member, token.epoch), ("manager", 7));
    assert_eq!((token.sandbox, token.generation), ("sandbox", 9));
    assert_eq!((token.boot, token.home), ("boot", "home"));
    let pinned = grant.target.borrowed_owner();
    assert_eq!(pinned.protocol, token.protocol);
    assert_eq!((pinned.member, pinned.epoch), (token.member, token.epoch));
    assert_eq!(
        (pinned.sandbox, pinned.generation),
        (token.sandbox, token.generation)
    );
    assert_eq!((pinned.boot, pinned.home), (token.boot, token.home));
    let qualified = ["reserve", "qualify"];
    let challenged = ["reserve", "qualify", "challenge"];
    let preproof = ["reserve", "qualify", "challenge", "readback"];
    let acknowledged = ["reserve", "qualify", "challenge", "readback", "acknowledge"];
    let proved = [
        "reserve",
        "qualify",
        "challenge",
        "readback",
        "acknowledge",
        "readback",
    ];
    for (matches, boot_differs, epoch_differs, until, reads, expected_calls, succeeds) in [
        (
            false,
            false,
            false,
            sufficient_until,
            vec![],
            qualified.as_slice(),
            false,
        ),
        (
            true,
            true,
            false,
            sufficient_until,
            vec![],
            challenged.as_slice(),
            false,
        ),
        (
            true,
            false,
            false,
            receiver_until,
            vec![],
            challenged.as_slice(),
            false,
        ),
        (
            true,
            false,
            false,
            sufficient_until,
            vec![Some(receiver_until)],
            preproof.as_slice(),
            false,
        ),
        (
            true,
            false,
            true,
            sufficient_until,
            vec![Some(sufficient_until)],
            acknowledged.as_slice(),
            false,
        ),
        (
            true,
            false,
            false,
            sufficient_until,
            vec![Some(sufficient_until), None],
            proved.as_slice(),
            false,
        ),
        (
            true,
            false,
            false,
            sufficient_until,
            vec![Some(sufficient_until), Some(sufficient_until)],
            proved.as_slice(),
            true,
        ),
    ] {
        let port = Recorder {
            grant: ReceiverGrant {
                until,
                ..grant.clone()
            },
            matches,
            challenge_boot_differs: boot_differs,
            acknowledgement_epoch_differs: epoch_differs,
            pending_operation: None,
            extension: None,
            readback_delay: Duration::ZERO,
            readbacks: Mutex::new(reads.into()),
            calls: Mutex::new(Vec::new()),
        };
        let deadline = started + Duration::from_millis(1_500);
        let run = confirm_receiver(&port, &scope, &sandbox, deadline);
        let confirmed = require_send(run).await.unwrap();
        assert_eq!(*port.calls.lock().unwrap(), expected_calls);
        assert!(port.readbacks.lock().unwrap().is_empty());
        assert_eq!(confirmed.is_some(), succeeds);
        if let Some(confirmed) = confirmed {
            assert_eq!(
                confirmed.receiver.acknowledgement.owner,
                grant.target.owner()
            );
            assert_eq!(confirmed.grant.target.handle, grant.target.handle);
            assert_eq!(confirmed.grant.until, sufficient_until);
            assert_eq!(confirmed.grant.observation().fence, 19);
            assert!(matches!(
                confirmed.grant.identity(),
                cma_operation_runner::receiver::ReceiverIdentityEvidence::Grant {
                    write_fence: 19,
                    ..
                }
            ));
            assert_eq!(confirmed.receiver.valid_until, receiver_until);
        }
    }

    for (operation, overall_ms, expected_ms, expected_calls) in [
        ("challenge", 300, 300, challenged.as_slice()),
        ("challenge", 1_500, 1_001, challenged.as_slice()),
        ("acknowledge", 300, 300, acknowledged.as_slice()),
        ("acknowledge", 1_500, 1_000, acknowledged.as_slice()),
    ] {
        let start = Instant::now();
        let until = start + Duration::from_millis(1_001);
        let port = Recorder {
            grant: ReceiverGrant {
                until,
                ..grant.clone()
            },
            matches: true,
            challenge_boot_differs: false,
            acknowledgement_epoch_differs: false,
            pending_operation: Some(operation),
            extension: None,
            readback_delay: Duration::ZERO,
            readbacks: Mutex::new(if operation == "acknowledge" {
                [Some(until)].into()
            } else {
                VecDeque::new()
            }),
            calls: Mutex::new(Vec::new()),
        };
        let deadline = start + Duration::from_millis(overall_ms);
        assert!(matches!(
            confirm_receiver(&port, &scope, &sandbox, deadline).await,
            Err("deadline")
        ));
        assert_eq!(*port.calls.lock().unwrap(), expected_calls);
        assert_eq!(Instant::now() - start, Duration::from_millis(expected_ms));
    }
}

fn require_send<T: Send>(value: T) -> T {
    value
}

#[tokio::test(start_paused = true)]
async fn renewing_sender_preserves_reply_and_deadline_order() {
    use cma_operation_runner::receiver::renewing_send::ConfirmedSandboxReceiver;
    let handle = RuntimeHandle::new("handle");
    let acknowledgement = SandboxOwnerAcknowledgement {
        owner: SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: RuntimeIdentity {
                sandbox_id: "sandbox".into(),
                generation: 3,
                boot_id: "boot".into(),
                home_identity: "home".into(),
            },
            instance_id: "manager".into(),
            epoch: 7,
        },
    };
    for (reply_at, renew_time, success, expected_ms, expected_reply) in [
        (200, 50, false, 200, Some("reply")),
        (500, 300, true, 633, Some("reply")),
        (500, 300, false, 633, None),
        (500, 667, true, 1_000, None),
        (1_000, 667, true, 1_000, None),
    ] {
        let started = Instant::now();
        let previous = started + Duration::from_millis(1_000);
        let polls = Mutex::new(Vec::new());
        let receiver = ConfirmedSandboxReceiver {
            handle: handle.clone(),
            acknowledgement: acknowledgement.clone(),
            valid_until: previous,
        };
        let reply = receiver
            .send_renewing(
                &handle,
                async {
                    tokio::time::sleep(Duration::from_millis(reply_at)).await;
                    polls.lock().unwrap().push("reply");
                    "reply"
                },
                |until| {
                    assert_eq!(until, previous);
                    polls.lock().unwrap().push("renew");
                    async move {
                        tokio::time::sleep(Duration::from_millis(renew_time)).await;
                        success.then_some(previous + Duration::from_millis(1_000))
                    }
                },
            )
            .await;
        assert_eq!(reply, expected_reply);
        assert_eq!(Instant::now() - started, Duration::from_millis(expected_ms));
        let expected = match reply_at {
            200 => &["reply"][..],
            500 => &["renew", "reply"][..],
            _ => &["renew"][..],
        };
        assert_eq!(*polls.lock().unwrap(), expected);
    }

    let started = Instant::now();
    let previous = started + Duration::from_millis(1_000);
    let requested = Mutex::new(Vec::new());
    let receiver = ConfirmedSandboxReceiver {
        handle: handle.clone(),
        acknowledgement,
        valid_until: previous,
    };
    assert_eq!(
        receiver
            .send(&RuntimeHandle::new("foreign"), async {
                panic!("foreign handle started the effect")
            })
            .await,
        None::<()>
    );
    assert_eq!(
        receiver.send(&handle, async { "ready" }).await,
        Some("ready")
    );
    let completed: Option<()> = receiver
        .send_renewing(&handle, pending(), |until| {
            let mut requested = requested.lock().unwrap();
            requested.push(until);
            let first = requested.len() == 1;
            async move {
                if !first {
                    return pending().await;
                }
                Some(until - Duration::from_millis(100))
            }
        })
        .await;
    assert_eq!(completed, None);
    assert_eq!(Instant::now(), previous);
    assert_eq!(
        receiver
            .send(&handle, async {
                panic!("expired receiver started the effect")
            })
            .await,
        None::<()>
    );
    let requested = requested.into_inner().unwrap();
    assert!(requested.len() > 1);
    assert!(requested.into_iter().all(|until| until == previous));
}

#[tokio::test(start_paused = true)]
async fn takeover_refresh_extends_before_challenge_and_rechecks_the_previous_deadline() {
    let sandbox = SandboxId("sandbox".into());
    let buckets = [sandbox_shard_id(sandbox.as_str())];
    let scope = WorkScope {
        member_instance_id: "manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 3,
    };
    let owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: RuntimeIdentity {
            sandbox_id: sandbox.0.clone(),
            generation: 9,
            boot_id: "boot".into(),
            home_identity: "home".into(),
        },
        instance_id: "manager".into(),
        epoch: 7,
    };
    let qualified = ["qualify"];
    let extended = ["qualify", "extend"];
    let challenged = ["qualify", "extend", "challenge"];
    let acknowledged = ["qualify", "extend", "challenge", "acknowledge"];
    let proved = ["qualify", "extend", "challenge", "acknowledge", "readback"];
    for (
        matches,
        extension_ms,
        boot_differs,
        epoch_differs,
        readback_ms,
        readback_delay_ms,
        expected_calls,
        renewed,
    ) in [
        (
            false,
            Some(1001),
            false,
            false,
            None,
            0,
            qualified.as_slice(),
            false,
        ),
        (
            true,
            None,
            false,
            false,
            None,
            0,
            extended.as_slice(),
            false,
        ),
        (
            true,
            Some(1000),
            false,
            false,
            None,
            0,
            challenged.as_slice(),
            false,
        ),
        (
            true,
            Some(1001),
            true,
            false,
            None,
            0,
            challenged.as_slice(),
            false,
        ),
        (
            true,
            Some(1001),
            false,
            true,
            None,
            0,
            acknowledged.as_slice(),
            false,
        ),
        (
            true,
            Some(1001),
            false,
            false,
            None,
            0,
            proved.as_slice(),
            false,
        ),
        (
            true,
            Some(1001),
            false,
            false,
            Some(1000),
            0,
            proved.as_slice(),
            false,
        ),
        (
            true,
            Some(1001),
            false,
            false,
            Some(1001),
            500,
            proved.as_slice(),
            false,
        ),
        (
            true,
            Some(1001),
            false,
            false,
            Some(1001),
            499,
            proved.as_slice(),
            true,
        ),
    ] {
        let started = Instant::now();
        let previous = started + Duration::from_millis(500);
        let port = Recorder {
            grant: ReceiverGrant {
                target: ReceiverTarget {
                    handle: RuntimeHandle::new("handle"),
                    runtime: owner.runtime.clone(),
                    member: owner.instance_id.clone(),
                    epoch: owner.epoch,
                },
                write_fence: 19,
                until: previous,
            },
            matches,
            challenge_boot_differs: boot_differs,
            acknowledgement_epoch_differs: epoch_differs,
            pending_operation: None,
            extension: extension_ms.map(|ms| started + Duration::from_millis(ms)),
            readback_delay: Duration::from_millis(readback_delay_ms),
            readbacks: Mutex::new(if expected_calls == proved.as_slice() {
                [readback_ms.map(|ms| started + Duration::from_millis(ms))].into()
            } else {
                VecDeque::new()
            }),
            calls: Mutex::new(Vec::new()),
        };
        let refresh = refresh_receiver(&port, &scope, &sandbox, &port.grant);
        assert_eq!(
            require_send(refresh).await.unwrap(),
            renewed.then_some(started + Duration::from_millis(1_000))
        );
        assert_eq!(*port.calls.lock().unwrap(), expected_calls);
        assert!(port.readbacks.lock().unwrap().is_empty());
    }
}
