use cma_operation_runner::agent_ownership::{
    acquisition_ops::{
        acquisition_outcome, release_attempt, renew_attempt, AcquisitionCasOutcome,
        OwnerAttemptError, OwnerAttemptPort,
    },
    renewal_diagnostics::RenewalDiagnostic,
    OwnershipError, OwnershipToken, PROTOCOL_VERSION,
};
use cma_types::AgentId;
use mongodb::{
    bson::{self, doc, Bson, DateTime, Document},
    error::{self, Error, ErrorKind, WriteFailure},
};

#[derive(Debug, PartialEq)]
enum Event {
    Read(String),
    Member(
        &'static str,
        String,
        Option<OwnershipToken>,
        Document,
        Document,
    ),
    Renew(Document, Vec<Document>),
    Release(Document, Document),
}

#[derive(Default)]
struct Transaction {
    events: Vec<Event>,
    member_match: u64,
    renew_row: Option<Document>,
    release_match: u64,
    fail_read: bool,
}

impl OwnerAttemptPort for Transaction {
    async fn open_with_read(&mut self, instance: &str) -> error::Result<()> {
        self.events.push(Event::Read(instance.to_owned()));
        if self.fail_read {
            return Err(Error::custom("first read failed"));
        }
        Ok(())
    }

    async fn write_member(
        &mut self,
        operation: &'static str,
        instance: &str,
        token: Option<&OwnershipToken>,
        command: impl FnOnce() -> (Document, Document) + Send,
    ) -> error::Result<u64> {
        let (filter, change) = command();
        self.events.push(Event::Member(
            operation,
            instance.to_owned(),
            token.cloned(),
            filter,
            change,
        ));
        Ok(self.member_match)
    }

    async fn renew_owner(
        &mut self,
        filter: Document,
        change: Vec<Document>,
    ) -> error::Result<Option<Document>> {
        self.events.push(Event::Renew(filter, change));
        Ok(self.renew_row.take())
    }

    async fn release_owner(&mut self, filter: Document, change: Document) -> error::Result<u64> {
        self.events.push(Event::Release(filter, change));
        Ok(self.release_match)
    }
}

fn token() -> OwnershipToken {
    OwnershipToken {
        agent_id: AgentId("agent".into()),
        instance_id: "member".into(),
        epoch: 7,
        protocol: PROTOCOL_VERSION,
    }
}

fn require_version(row: &Document) -> Result<(), String> {
    if row.get_i64("document_schema_version").ok() == Some(1) {
        Ok(())
    } else {
        Err("wrong schema".into())
    }
}

#[tokio::test]
async fn renewal_reads_then_fences_then_renews_the_exact_owner() {
    let owner = token();
    let mut transaction = Transaction {
        member_match: 1,
        renew_row: Some(doc! {
            "document_schema_version": 1_i64, "_id": "agent", "instance_id": "member",
            "epoch": 7_i64, "protocol": i64::from(PROTOCOL_VERSION),
            "expires_at": DateTime::from_millis(16_321),
        }),
        ..Transaction::default()
    };
    let lease = renew_attempt(
        &mut transaction,
        &mut RenewalDiagnostic::new(&owner),
        require_version,
    )
    .await
    .unwrap();
    assert_eq!(lease.token, owner);
    assert_eq!(lease.expires_at_ms, 16_321);
    assert_eq!(
        transaction.events,
        vec![
            Event::Read("member".into()),
            Event::Member(
                "renew",
                "member".into(),
                Some(owner),
                doc! {
                    "_id": "member", "draining": false, "protocol": i64::from(PROTOCOL_VERSION),
                    "$expr": {"$gt": ["$expires_at", "$$NOW"]},
                },
                doc! {"$inc": {"renewal_revision": 1_i64}},
            ),
            Event::Renew(
                doc! {
                    "_id": "agent", "instance_id": "member", "protocol": i64::from(PROTOCOL_VERSION),
                    "epoch": 7_i64, "$expr": {"$gt": ["$expires_at", "$$NOW"]},
                },
                vec![doc! {"$set": {"expires_at": {"$add": ["$$NOW", 15_000_i64]}}}],
            ),
        ]
    );
}

#[tokio::test]
async fn renewal_preserves_the_read_fence_and_post_image_refusals() {
    let owner = token();
    for matched in [0, 1, 2] {
        let mut transaction = Transaction {
            member_match: matched,
            ..Transaction::default()
        };
        assert!(matches!(
            renew_attempt(
                &mut transaction,
                &mut RenewalDiagnostic::new(&owner),
                require_version
            )
            .await,
            Err(OwnerAttemptError::Domain(OwnershipError::Stale))
        ));
        if matched == 1 {
            assert!(matches!(
                &*transaction.events,
                [Event::Read(_), Event::Member(..), Event::Renew(..)]
            ));
        } else {
            assert!(matches!(
                &*transaction.events,
                [Event::Read(_), Event::Member(..)]
            ));
        }
    }

    let mut transaction = Transaction {
        fail_read: true,
        ..Transaction::default()
    };
    let Err(OwnerAttemptError::Driver(error)) = renew_attempt(
        &mut transaction,
        &mut RenewalDiagnostic::new(&owner),
        require_version,
    )
    .await
    else {
        panic!("driver error must reach the transaction");
    };
    assert_eq!(error.get_custom::<&str>(), Some(&"first read failed"));
    assert_eq!(transaction.events, vec![Event::Read("member".into())]);
}

#[tokio::test]
async fn release_accepts_the_expired_exact_token_and_only_decrements_once() {
    let owner = token();
    for matched in [0, 1, 2] {
        let mut transaction = Transaction {
            release_match: matched,
            ..Transaction::default()
        };
        assert!(release_attempt(&mut transaction, &owner)
            .await
            .unwrap()
            .is_none());
        let mut expected = vec![
            Event::Read("member".into()),
            Event::Release(
                doc! {
                    "_id": "agent", "instance_id": "member", "protocol": i64::from(PROTOCOL_VERSION),
                    "epoch": 7_i64,
                },
                doc! {"$set": {"instance_id": Bson::Null, "expires_at": DateTime::from_millis(0)}},
            ),
        ];
        if matched == 1 {
            expected.push(Event::Member(
                "release",
                "member".into(),
                None,
                doc! {"_id": "member", "owned_agents": {"$gt": 0_i64}},
                doc! {"$inc": {"owned_agents": -1_i64}},
            ));
        }
        assert_eq!(transaction.events, expected);
    }
}

#[test]
fn acquisition_cas_preserves_driver_error_classes() {
    use AcquisitionCasOutcome::{Applied, Other, StaleFence, Unknown, WriteConflict};
    assert_eq!(acquisition_outcome(&Ok(Some(doc! {}))), Applied);
    assert_eq!(acquisition_outcome(&Ok(None)), StaleFence);
    for (code, expected) in [(111, Other), (112, WriteConflict), (113, Other)] {
        let wire = doc! {"code": code, "errmsg": "statement failed"};
        let command = ErrorKind::Command(bson::deserialize_from_document(wire.clone()).unwrap());
        let write = ErrorKind::Write(WriteFailure::WriteError(
            bson::deserialize_from_document(wire).unwrap(),
        ));
        assert_eq!(acquisition_outcome(&Err(command.into())), expected);
        assert_eq!(acquisition_outcome(&Err(write.into())), expected);
    }
    let concern = ErrorKind::Write(WriteFailure::WriteConcernError(
        bson::deserialize_from_document(doc! {"code": 112, "errmsg": "ambiguous write"}).unwrap(),
    ));
    assert_eq!(acquisition_outcome(&Err(concern.into())), Unknown);
    let io = ErrorKind::from(std::io::ErrorKind::TimedOut);
    assert_eq!(acquisition_outcome(&Err(io.into())), Unknown);
    assert_eq!(acquisition_outcome(&Err(Error::custom("other"))), Other);
}
