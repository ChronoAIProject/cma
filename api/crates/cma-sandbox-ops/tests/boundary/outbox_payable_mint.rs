use std::sync::Mutex;

use cma_sandbox_ops::{
    outbox_payable_mint::{reference_payable_mint, PayableMintPort},
    outbox_payable_mint_rules::*,
};
use cma_types::{CompensationDebtKind, OutboxStatus};

fn requested() -> MintCoordinates<&'static str> {
    MintCoordinates {
        operation: "mint",
        provider: "provider",
        digest: "digest",
    }
}

fn stored(operation: &str, provider: &str, digest: &str) -> MintCoordinates<String> {
    MintCoordinates {
        operation: operation.into(),
        provider: provider.into(),
        digest: digest.into(),
    }
}

#[test]
fn payable_targets_match_all_three_coordinates() {
    let mint = requested();
    let exact = || stored("mint", "provider", "digest");
    let exact_payload = PayablePayload::Targets(vec![None, Some(exact())]);
    assert!(payable_payload(exact_payload, &mint));
    assert!(!payable_payload(PayablePayload::Targets(vec![]), &mint));
    for candidate in [
        stored("foreign", "provider", "digest"),
        stored("mint", "foreign", "digest"),
        stored("mint", "provider", "foreign"),
    ] {
        assert!(!payable_payload(
            PayablePayload::Targets(vec![Some(candidate)]),
            &mint
        ));
    }
    for (keys, unobserved, expected) in [(0, false, true), (1, false, false), (0, true, false)] {
        assert_eq!(
            payable_payload(
                PayablePayload::Historical {
                    mint: Some(exact()),
                    keys,
                    unobserved,
                },
                &mint,
            ),
            expected
        );
    }
    assert!(!payable_payload(PayablePayload::Other, &mint));
}

#[test]
fn payable_reference_keeps_the_original_resource_and_admission() {
    let retirement = ReferenceOrigin {
        resource: ReferenceResource::Agent("agent"),
        op_id: "retire",
        op_fence: 11,
    };
    assert!(payable_reference_origin(None, retirement));
    assert!(payable_reference_origin(Some(retirement), retirement));
    for (resource, op_id, op_fence, allowed) in [
        (ReferenceResource::Agent("agent"), "foreign", 10, true),
        (ReferenceResource::Agent("agent"), "foreign", 11, false),
        (ReferenceResource::Agent("agent"), "retire", 12, false),
        (ReferenceResource::Workspace("agent"), "foreign", 12, true),
        (ReferenceResource::Agent("other"), "foreign", 12, true),
    ] {
        assert_eq!(
            payable_reference_origin(
                Some(ReferenceOrigin {
                    resource,
                    op_id,
                    op_fence,
                }),
                retirement,
            ),
            allowed
        );
    }
}

type Error = &'static str;

struct Recorder {
    events: Mutex<Vec<&'static str>>,
    identity: Result<(), Error>,
    kind: CompensationDebtKind,
    owner: Result<&'static str, Error>,
    sandbox: Result<&'static str, Error>,
    retirement: Result<bool, Error>,
    status: Result<OutboxStatus, Error>,
    settled: Result<bool, Error>,
    pending: Result<bool, Error>,
    source: Option<&'static str>,
    guard: Result<Option<u8>, Error>,
    linked: bool,
    historical: bool,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            events: Mutex::default(),
            identity: Ok(()),
            kind: CompensationDebtKind::CredentialRevoke,
            owner: Ok("owner"),
            sandbox: Ok("sandbox"),
            retirement: Ok(true),
            status: Ok(OutboxStatus::Pending),
            settled: Ok(true),
            pending: Ok(true),
            source: None,
            guard: Ok(Some(9)),
            linked: true,
            historical: false,
        }
    }
}

impl Recorder {
    fn record(&self, event: &'static str) {
        self.events.lock().unwrap().push(event);
    }
}

#[async_trait::async_trait]
impl PayableMintPort for Recorder {
    type Error = Error;
    type Row = u8;
    type Transaction = u8;

    fn verify_identity(&self) -> Result<(), Error> {
        self.record("identity");
        self.identity
    }

    fn invalid_mint(&self) -> Error {
        self.record("invalid mint");
        "target"
    }

    fn kind(&self) -> Result<CompensationDebtKind, Error> {
        self.record("kind");
        Ok(self.kind)
    }

    fn owner(&self) -> Result<&str, Error> {
        self.record("owner");
        self.owner
    }

    fn sandbox(&self) -> Result<&str, Error> {
        self.record("sandbox");
        self.sandbox
    }

    fn matches_retirement(&self) -> Result<bool, Error> {
        self.record("retirement");
        self.retirement
    }

    fn status(&self) -> Result<OutboxStatus, Error> {
        self.record("status");
        self.status
    }

    async fn settled(&self, tx: &mut u8) -> Result<bool, Error> {
        assert_eq!(*tx, 7);
        *tx += 1;
        self.record("settled");
        self.settled
    }

    fn pending_state(&self) -> Result<bool, Error> {
        self.record("pending");
        self.pending
    }

    fn source_guard(&self) -> Result<Option<&str>, Error> {
        self.record("source");
        Ok(self.source)
    }

    async fn read_guard(&self, tx: &mut u8, key: &str) -> Result<Option<u8>, Error> {
        assert_eq!(*tx, 7);
        assert_eq!(key, "guard");
        *tx += 1;
        self.record("read guard");
        self.guard
    }

    fn linked_guard(&self, guard: &u8) -> bool {
        assert_eq!(*guard, 9);
        self.record("link guard");
        self.linked
    }

    fn payload(&self) -> Result<PayablePayload, Error> {
        self.record("payload");
        let exact = stored("mint", "provider", "digest");
        Ok(if self.historical {
            PayablePayload::Historical {
                mint: Some(exact),
                keys: 0,
                unobserved: false,
            }
        } else {
            PayablePayload::Targets(vec![None, Some(exact)])
        })
    }
}

async fn run(
    port: Recorder,
    request: PayableRequest<'_>,
) -> (Result<bool, Error>, Vec<&'static str>) {
    let mut tx = 7;
    let pass = reference_payable_mint(&port, &mut tx, "owner", "sandbox", request);
    fn assert_send(_: &impl Send) {}
    assert_send(&pass);
    let result = pass.await;
    (result, port.events.into_inner().unwrap())
}

#[tokio::test]
async fn payable_mint_preserves_read_order_and_refusals() {
    let mint = || PayableRequest::Mint(requested());
    let bad_identity = Recorder {
        identity: Err("identity"),
        ..Recorder::default()
    };
    assert_eq!(
        run(bad_identity, PayableRequest::Key).await,
        (Err("identity"), vec!["identity"])
    );
    assert_eq!(
        run(Recorder::default(), PayableRequest::Key).await,
        (Err("target"), vec!["identity", "invalid mint"])
    );
    let wrong_kind = Recorder {
        kind: CompensationDebtKind::ChannelUnbind,
        owner: Err("owner"),
        ..Recorder::default()
    };
    assert_eq!(
        run(wrong_kind, mint()).await,
        (Ok(false), vec!["identity", "kind"])
    );
    let wrong_owner = Recorder {
        owner: Ok("foreign"),
        sandbox: Err("sandbox"),
        ..Recorder::default()
    };
    assert_eq!(
        run(wrong_owner, mint()).await,
        (Ok(false), vec!["identity", "kind", "owner"])
    );
    let wrong_sandbox = Recorder {
        sandbox: Ok("foreign"),
        retirement: Err("retirement"),
        ..Recorder::default()
    };
    assert_eq!(
        run(wrong_sandbox, mint()).await,
        (Ok(false), vec!["identity", "kind", "owner", "sandbox"])
    );
    let wrong_retirement = Recorder {
        retirement: Ok(false),
        status: Err("status"),
        ..Recorder::default()
    };
    let mut prefix = vec!["identity", "kind", "owner", "sandbox", "retirement"];
    assert_eq!(
        run(wrong_retirement, mint()).await,
        (Ok(false), prefix.clone())
    );
    prefix.push("status");
    let dead = Recorder {
        status: Ok(OutboxStatus::DeadLetter),
        ..Recorder::default()
    };
    assert_eq!(run(dead, mint()).await, (Ok(false), prefix.clone()));
    let settled = Recorder {
        status: Ok(OutboxStatus::Settled),
        historical: true,
        ..Recorder::default()
    };
    prefix.extend(["settled", "payload"]);
    assert_eq!(run(settled, mint()).await, (Ok(true), prefix));
}

#[tokio::test]
async fn payable_mint_reads_the_exact_source_guard_before_the_payload() {
    let mint = || PayableRequest::Mint(requested());
    let source = || Recorder {
        source: Some("guard"),
        ..Recorder::default()
    };
    let mut prefix = vec![
        "identity",
        "kind",
        "owner",
        "sandbox",
        "retirement",
        "status",
        "pending",
    ];
    let invalid = Recorder {
        pending: Ok(false),
        ..source()
    };
    assert_eq!(run(invalid, mint()).await, (Ok(false), prefix.clone()));
    prefix.extend(["source", "read guard"]);
    let missing = Recorder {
        guard: Ok(None),
        ..source()
    };
    assert_eq!(run(missing, mint()).await, (Ok(false), prefix.clone()));
    let failed = Recorder {
        guard: Err("read failed"),
        ..source()
    };
    assert_eq!(
        run(failed, mint()).await,
        (Err("read failed"), prefix.clone())
    );
    prefix.push("link guard");
    let unlinked = Recorder {
        linked: false,
        ..source()
    };
    assert_eq!(run(unlinked, mint()).await, (Ok(false), prefix.clone()));
    prefix.push("payload");
    assert_eq!(run(source(), mint()).await, (Ok(true), prefix));
}
