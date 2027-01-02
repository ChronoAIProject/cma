use cma_operation_runner::receiver::confirmation::{
    confirm_receiver, owner_token, refresh_receiver, ReceiverConfirmationPort, ReceiverGrant,
};
use cma_operation_runner::receiver::targets::ReceiverTarget;
use cma_runtime_wire::{
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxReceiverLease, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
        SANDBOX_RECEIVER_LEASE_MS,
    },
    runtime::RuntimeHandle,
    wire::v4::RuntimeIdentity,
};
use cma_sandbox_domain::{ownership::PROTOCOL_VERSION, placement::WorkScope};
use cma_types::{sandbox_shard_id, SandboxId};
use std::{collections::VecDeque, future::pending, future::Future, sync::Mutex, time::Duration};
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
    /// The operation can hold a startup receiver.
    startup: bool,
    offered_ms: u64,
    /// The caller holds a prepared transport. Its hooks then appear in `calls`.
    prepared: bool,
    armed: Mutex<Option<Instant>>,
    /// How long the pinned connection proves its receiver after the renewal.
    connection_proof: Duration,
}

impl Recorder {
    fn standard(grant: ReceiverGrant) -> Self {
        Self {
            grant,
            matches: true,
            challenge_boot_differs: false,
            acknowledgement_epoch_differs: false,
            pending_operation: None,
            extension: None,
            readback_delay: Duration::ZERO,
            readbacks: Mutex::default(),
            calls: Mutex::default(),
            startup: false,
            offered_ms: SANDBOX_RECEIVER_LEASE_MS,
            prepared: false,
            armed: Mutex::default(),
            connection_proof: Duration::ZERO,
        }
    }

    fn hook(&self, name: &'static str) {
        if self.prepared {
            self.calls.lock().unwrap().push(name);
        }
    }
}

impl<'request> ReceiverConfirmationPort<&'request SandboxId> for Recorder {
    type Error = &'static str;
    const STARTUP_REFRESH_MS: u64 = 4_000;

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

    fn offer_conflict(&self) -> Self::Error {
        "conflict"
    }

    fn startup_eligible(&self, _: &SandboxId) -> bool {
        self.startup
    }

    fn startup_opt_in(&self, _: &SandboxId, grant_remaining_ms: u64) -> bool {
        self.startup && grant_remaining_ms >= Self::STARTUP_REFRESH_MS
    }

    fn holds_prepared_receiver(&self) -> bool {
        self.prepared
    }

    fn arm_confirmation(&self, until: Instant) {
        self.hook("arm");
        *self.armed.lock().unwrap() = Some(until);
    }

    async fn readback_acknowledged_grant(
        &self,
        scope: &WorkScope<'_>,
        request: &'request SandboxId,
        grant: &ReceiverGrant,
        acknowledgement: &SandboxOwnerAcknowledgement,
    ) -> Result<Option<Instant>, Self::Error> {
        assert_eq!(acknowledgement.owner, self.grant.target.owner());
        let observed = self.readback_grant(scope, request, grant).await;
        self.hook("prove");
        observed
    }

    async fn on_pinned_connection<T, F>(
        &self,
        handle: &RuntimeHandle,
        acknowledgement: &SandboxOwnerAcknowledgement,
        renewal: F,
    ) -> Result<T, Self::Error>
    where
        T: Send,
        F: Future<Output = Result<T, Self::Error>> + Send,
    {
        assert_eq!(*handle, self.grant.target.handle);
        assert_eq!(acknowledgement.owner, self.grant.target.owner());
        self.hook("pin");
        let renewed = renewal.await?;
        if !self.connection_proof.is_zero() {
            tokio::time::sleep(self.connection_proof).await;
        }
        self.hook("prove");
        Ok(renewed)
    }

    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, Self::Error> {
        self.calls.lock().unwrap().push("challenge");
        assert!(self.startup || !startup_receiver);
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
            valid_for_ms: self.offered_ms,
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
            ..Recorder::standard(grant.clone())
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
            ..Recorder::standard(grant.clone())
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
            lease: SandboxReceiverLease::Standard,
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
        lease: SandboxReceiverLease::Standard,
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
        let grant = ReceiverGrant {
            target: ReceiverTarget {
                handle: RuntimeHandle::new("handle"),
                runtime: owner.runtime.clone(),
                member: owner.instance_id.clone(),
                epoch: owner.epoch,
            },
            write_fence: 19,
            until: previous,
        };
        let port = Recorder {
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
            ..Recorder::standard(grant)
        };
        let refresh = refresh_receiver(
            &port,
            &scope,
            &sandbox,
            &port.grant,
            SandboxReceiverLease::Standard,
        );
        assert_eq!(
            require_send(refresh).await.unwrap(),
            renewed.then_some(started + Duration::from_millis(1_000))
        );
        assert_eq!(*port.calls.lock().unwrap(), expected_calls);
        assert!(port.readbacks.lock().unwrap().is_empty());
    }
}

fn pinned_grant(sandbox: &SandboxId, until: Instant) -> ReceiverGrant {
    ReceiverGrant {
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
        until,
    }
}

const CONFIRMED: [&str; 6] = [
    "reserve",
    "qualify",
    "challenge",
    "readback",
    "acknowledge",
    "readback",
];

#[tokio::test(start_paused = true)]
async fn takeover_confirmation_installs_only_the_lease_that_it_asked_for() {
    use SandboxReceiverLease::{Standard, Startup};
    let sandbox = SandboxId("sandbox".into());
    let buckets = [sandbox_shard_id(sandbox.as_str())];
    let scope = WorkScope {
        member_instance_id: "manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 3,
    };
    // startup operation, grant, offer, first and second readback, calls, lease
    for (startup, grant_ms, offered_ms, reads, calls, lease) in [
        (true, 4_000, 3_000, vec![3_001, 3_001], 6, Some(Startup)),
        (true, 4_000, 1_000, vec![1_001, 1_001], 6, Some(Standard)),
        // The startup lease must be covered by each readback, not only by the first grant.
        (true, 4_000, 3_000, vec![3_000], 4, None),
        (true, 4_000, 3_000, vec![3_001, 3_000], 6, None),
        // An unknown offer, and a startup offer to a challenge that did not ask for it.
        (true, 4_000, 2_000, vec![], 3, None),
        (true, 3_999, 3_000, vec![], 3, None),
        (false, 8_000, 3_000, vec![], 3, None),
    ] {
        let started = Instant::now();
        let after = |ms| started + Duration::from_millis(ms);
        let port = Recorder {
            startup,
            offered_ms,
            readbacks: Mutex::new(reads.into_iter().map(|ms| Some(after(ms))).collect()),
            ..Recorder::standard(pinned_grant(&sandbox, after(grant_ms)))
        };
        let confirmed = confirm_receiver(&port, &scope, &sandbox, after(1_500))
            .await
            .unwrap();
        assert_eq!(*port.calls.lock().unwrap(), CONFIRMED[..calls]);
        assert!(port.readbacks.lock().unwrap().is_empty());
        assert_eq!(
            confirmed.map(|confirmed| (confirmed.receiver.lease, confirmed.receiver.valid_until)),
            lease.map(|lease| (lease, after(lease.millis())))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn takeover_confirmation_keeps_the_prepared_receiver_inside_the_grant() {
    let sandbox = SandboxId("sandbox".into());
    let buckets = [sandbox_shard_id(sandbox.as_str())];
    let scope = WorkScope {
        member_instance_id: "manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 3,
    };
    let proved = [
        "reserve",
        "qualify",
        "challenge",
        "readback",
        "arm",
        "acknowledge",
        "readback",
        "prove",
    ];
    // The prepared transport is used only under a grant longer than the lease.
    // Its acknowledgement ends with the local lease or the request, whichever is first.
    for (grant_ms, request_ms, calls, armed_ms) in [
        (1_000, 1_500, 2, None),
        (1_001, 1_500, 8, Some(1_000)),
        (1_001, 900, 8, Some(900)),
    ] {
        let started = Instant::now();
        let after = |ms| started + Duration::from_millis(ms);
        let port = Recorder {
            prepared: true,
            readbacks: Mutex::new(if armed_ms.is_some() {
                [Some(after(grant_ms)), Some(after(grant_ms))].into()
            } else {
                VecDeque::new()
            }),
            ..Recorder::standard(pinned_grant(&sandbox, after(grant_ms)))
        };
        let confirmed = confirm_receiver(&port, &scope, &sandbox, after(request_ms))
            .await
            .unwrap();
        assert_eq!(*port.calls.lock().unwrap(), proved[..calls]);
        assert_eq!(*port.armed.lock().unwrap(), armed_ms.map(after));
        assert_eq!(confirmed.is_some(), armed_ms.is_some());
    }
}

#[tokio::test(start_paused = true)]
async fn takeover_refresh_renews_only_the_installed_lease_on_its_connection() {
    use SandboxReceiverLease::{Standard, Startup};
    let sandbox = SandboxId("sandbox".into());
    let buckets = [sandbox_shard_id(sandbox.as_str())];
    let scope = WorkScope {
        member_instance_id: "manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 3,
    };
    let order = [
        "qualify",
        "pin",
        "extend",
        "challenge",
        "acknowledge",
        "readback",
        "prove",
    ];
    // installed lease, startup operation, extended grant, offer, connection proof, calls, result
    for (lease, startup, extended_ms, offered_ms, proof_ms, calls, expected) in [
        (Startup, true, 4_000, 3_000, 0, 7, Ok(Some(3_000))),
        (Standard, true, 4_000, 1_000, 0, 7, Ok(Some(1_000))),
        // The final sample is taken after the connection has proved its receiver.
        (Standard, false, 1_001, 1_000, 499, 7, Ok(Some(1_000))),
        (Standard, false, 1_001, 1_000, 500, 7, Ok(None)),
        (Standard, false, 1_001, 1_000, 501, 6, Err("deadline")),
        // Another offer than the installed lease is a conflict, never a shorter or longer lease.
        (Startup, true, 4_000, 1_000, 0, 4, Err("conflict")),
        (Standard, true, 4_000, 3_000, 0, 4, Err("conflict")),
    ] {
        let started = Instant::now();
        let after = |ms| started + Duration::from_millis(ms);
        let port = Recorder {
            startup,
            offered_ms,
            prepared: true,
            connection_proof: Duration::from_millis(proof_ms),
            extension: Some(after(extended_ms)),
            readbacks: Mutex::new(if calls > 4 {
                [Some(after(extended_ms))].into()
            } else {
                VecDeque::new()
            }),
            ..Recorder::standard(pinned_grant(&sandbox, after(500)))
        };
        let renewed = refresh_receiver(&port, &scope, &sandbox, &port.grant, lease).await;
        assert_eq!(renewed, expected.map(|until| until.map(after)));
        assert_eq!(*port.calls.lock().unwrap(), order[..calls]);
        assert!(port.readbacks.lock().unwrap().is_empty());
    }

    // A startup receiver is not challenged when the extended grant is too short
    // or its operation no longer qualifies.
    for (startup, extended_ms) in [(true, 3_999), (false, 8_000)] {
        let started = Instant::now();
        let after = |ms| started + Duration::from_millis(ms);
        let port = Recorder {
            startup,
            offered_ms: 3_000,
            prepared: true,
            extension: Some(after(extended_ms)),
            ..Recorder::standard(pinned_grant(&sandbox, after(500)))
        };
        let renewed = refresh_receiver(&port, &scope, &sandbox, &port.grant, Startup).await;
        assert_eq!(renewed, Ok(None));
        assert_eq!(
            *port.calls.lock().unwrap(),
            ["qualify", "pin", "extend", "prove"]
        );
    }

    // At its previous deadline the grant is not even qualified again.
    let port = Recorder::standard(pinned_grant(&sandbox, Instant::now()));
    let renewed = refresh_receiver(&port, &scope, &sandbox, &port.grant, Standard).await;
    assert_eq!(renewed, Ok(None));
    assert!(port.calls.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn renewing_sender_starts_after_a_third_of_the_installed_lease() {
    use cma_operation_runner::receiver::renewing_send::ConfirmedSandboxReceiver;
    let sandbox = SandboxId("sandbox".into());
    for (lease, renewal_ms) in [
        (SandboxReceiverLease::Standard, 333),
        (SandboxReceiverLease::Startup, 1_000),
    ] {
        let started = Instant::now();
        let target = pinned_grant(&sandbox, started).target;
        let receiver = ConfirmedSandboxReceiver {
            handle: target.handle.clone(),
            acknowledgement: SandboxOwnerAcknowledgement {
                owner: target.owner(),
            },
            valid_until: started + Duration::from_millis(lease.millis()),
            lease,
        };
        let first = Mutex::new(None);
        let ended: Option<()> = receiver
            .send_renewing(&target.handle, pending(), |_| {
                *first.lock().unwrap() = Some(Instant::now() - started);
                async { None }
            })
            .await;
        assert_eq!(ended, None);
        assert_eq!(
            *first.lock().unwrap(),
            Some(Duration::from_millis(renewal_ms))
        );
    }
}
