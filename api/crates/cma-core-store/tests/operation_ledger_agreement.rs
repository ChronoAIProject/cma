use std::{
    net::IpAddr,
    ops::AsyncFn,
    panic::{resume_unwind, AssertUnwindSafe},
    time::{Duration, SystemTime},
};

use cma_core_store::{
    operation_claims::{rules, OPERATIONS},
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};
use futures_util::FutureExt as _;
use layer2_core::{OperationClaim, OperationReservation, OperationStore, StoreError, SubjectId};
use mongodb::{
    bson::DateTime,
    options::{ClientOptions, ServerAddress},
    Client, Collection, Database,
};

#[path = "../src/operation_claims/document.rs"]
mod document;
#[path = "../src/operation_claims/selectors.rs"]
mod selectors;

#[path = "operation_ledger_agreement/memory.rs"]
mod memory;

use document::OperationDoc;
use selectors::{expired_filter, id_filter, recovery_filter};

use memory::MemoryLedger;

#[derive(Clone, Debug, PartialEq, Eq)]
struct LedgerRow {
    claim_id: String,
    fingerprint: [u8; 32],
    lease_deadline: SystemTime,
    recovery_required: bool,
    outcome: Option<Vec<u8>>,
    outcome_deadline: Option<SystemTime>,
}

#[derive(Clone, Copy, Debug)]
enum Deadline {
    Lease,
    Outcome,
}

#[async_trait::async_trait]
trait AgreementLedger: OperationStore {
    async fn row(&self, claim: &OperationClaim) -> Option<LedgerRow>;
    async fn deadline_matches(
        &self,
        claim: &OperationClaim,
        deadline: Deadline,
        comparison_time: SystemTime,
    ) -> bool;
}

struct MongoLedger {
    store: CoreStore,
    rows: Collection<OperationDoc>,
}

impl MongoLedger {
    fn open(database: Database) -> Self {
        Self {
            store: CoreStore::new(database.clone()),
            rows: cma_kit_mongo::majority_collection(&database, OPERATIONS),
        }
    }
}

#[async_trait::async_trait]
impl OperationStore for MongoLedger {
    async fn reserve(&self, claim: &OperationClaim) -> Result<OperationReservation, StoreError> {
        self.store.reserve(claim).await
    }

    async fn reserve_detailed(
        &self,
        claim: &OperationClaim,
    ) -> Result<(OperationReservation, bool), StoreError> {
        self.store.reserve_detailed(claim).await
    }

    async fn complete(&self, claim: &OperationClaim, outcome: Vec<u8>) -> Result<(), StoreError> {
        self.store.complete(claim, outcome).await
    }
}

#[async_trait::async_trait]
impl AgreementLedger for MongoLedger {
    async fn row(&self, claim: &OperationClaim) -> Option<LedgerRow> {
        self.rows
            .find_one(id_filter(claim))
            .await
            .unwrap()
            .map(|row| {
                assert_eq!(row.document_schema_version, DOCUMENT_SCHEMA_VERSION);
                let fingerprint = row.fingerprint.bytes.as_slice().try_into().unwrap();
                LedgerRow {
                    claim_id: row.claim_id.unwrap(),
                    fingerprint,
                    lease_deadline: row.lease_expires_at.unwrap().to_system_time(),
                    recovery_required: row.recovery_required,
                    outcome: row.outcome.map(|outcome| outcome.bytes),
                    outcome_deadline: row.expires_at.map(|deadline| deadline.to_system_time()),
                }
            })
    }

    async fn deadline_matches(
        &self,
        claim: &OperationClaim,
        deadline: Deadline,
        comparison_time: SystemTime,
    ) -> bool {
        // Reserve samples the wall clock. Use its actual Mongo predicates with
        // explicit millisecond instants to exercise equality deterministically.
        let filter = match deadline {
            Deadline::Lease => recovery_filter(claim, comparison_time),
            Deadline::Outcome => expired_filter(claim, comparison_time),
        };
        self.rows.find_one(filter).await.unwrap().is_some()
    }
}

fn claim(key: &str, fingerprint: u8, lease_expires_at: SystemTime) -> OperationClaim {
    OperationClaim::new(
        SubjectId("subject-a".into()),
        "create-resource",
        key,
        [fingerprint; 32],
        lease_expires_at,
        Duration::from_secs(86_400),
    )
}

fn claim_with_lease(
    key: &str,
    fingerprint: u8,
    lease_expires_at: SystemTime,
    outcome_retention: Duration,
) -> OperationClaim {
    OperationClaim::new(
        SubjectId("subject-a".into()),
        "create-resource",
        key,
        [fingerprint; 32],
        lease_expires_at,
        outcome_retention,
    )
}

fn scoped_claim(
    subject: &str,
    operation: &str,
    key: &str,
    fingerprint: u8,
    lease_expires_at: SystemTime,
) -> OperationClaim {
    OperationClaim::new(
        SubjectId(subject.into()),
        operation,
        key,
        [fingerprint; 32],
        lease_expires_at,
        Duration::from_secs(86_400),
    )
}

async fn assert_row(
    ledger: &impl AgreementLedger,
    claim: &OperationClaim,
    recovery_required: bool,
    outcome: Option<&[u8]>,
) -> LedgerRow {
    let row = ledger.row(claim).await.expect("stored claim");
    assert_eq!(row.claim_id, claim.claim_id());
    assert_eq!(&row.fingerprint, claim.fingerprint());
    assert_eq!(
        row.lease_deadline,
        DateTime::from_system_time(claim.lease_expires_at()).to_system_time()
    );
    assert_eq!(row.recovery_required, recovery_required);
    assert_eq!(row.outcome.as_deref(), outcome);
    assert_eq!(row.outcome_deadline.is_some(), outcome.is_some());
    if let Some(deadline) = row.outcome_deadline {
        assert_eq!(
            deadline,
            DateTime::from_system_time(deadline).to_system_time()
        );
    }
    row
}

async fn assert_deadline_edges(
    ledger: &impl AgreementLedger,
    claim: &OperationClaim,
    deadline: Deadline,
    at: SystemTime,
) {
    let millisecond = Duration::from_millis(1);
    for (comparison_time, expected) in [
        (at - millisecond, false),
        (at - Duration::from_micros(1), false),
        (at, true),
        (at + Duration::from_micros(875), true),
        (at + millisecond, true),
    ] {
        assert_eq!(
            ledger
                .deadline_matches(claim, deadline, comparison_time)
                .await,
            expected,
            "{deadline:?} at {comparison_time:?} with deadline {at:?}"
        );
    }
}

fn assert_malformed(result: Result<(), StoreError>, detail: &str) {
    assert_eq!(result, Err(StoreError::Malformed(detail.into())));
}

async fn concurrent_completion_keeps_one_outcome<L: AgreementLedger>(
    first: &L,
    second: &L,
    lease_deadline: SystemTime,
) -> (OperationClaim, LedgerRow) {
    let owner = claim("agreement-completion-race", 6, lease_deadline);
    let left_bytes = b"first result";
    let right_bytes = b"second result";
    assert_eq!(
        first.reserve(&owner).await.unwrap(),
        OperationReservation::Acquired
    );
    let (left, right) = tokio::join!(
        first.complete(&owner, left_bytes.to_vec()),
        second.complete(&owner, right_bytes.to_vec())
    );
    let (expected, refused) = match (left, right) {
        (Ok(()), Err(error)) => (&left_bytes[..], error),
        (Err(error), Ok(())) => (&right_bytes[..], error),
        other => panic!("exactly one distinct outcome must be accepted: {other:?}"),
    };
    assert_malformed(
        Err(refused),
        "operation claim already holds a different outcome",
    );
    let saved = assert_row(second, &owner, false, Some(expected)).await;
    (owner, saved)
}

async fn agreement_cases<L: AgreementLedger>(open: impl AsyncFn() -> L) {
    use OperationReservation::{
        Acquired, Complete, FingerprintMismatch, Pending, RecoveryRequired,
    };

    const STALE_CLAIM: &str = "operation claim was replaced before completion";

    let first = open().await;
    let second = open().await;
    let now = DateTime::from_system_time(SystemTime::now()).to_system_time();
    let live = now + Duration::from_secs(600);
    let expired = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    let exact = b"\x00accepted\xff";
    let competing = b"other outcome";

    let left = claim("agreement-race", 4, live);
    let right = claim("agreement-race", 4, live);
    let (left_result, right_result) = tokio::join!(
        first.reserve_detailed(&left),
        second.reserve_detailed(&right)
    );
    let (owner, observer) = match (left_result.unwrap(), right_result.unwrap()) {
        ((Acquired, false), (Pending, false)) => (&left, &right),
        ((Pending, false), (Acquired, false)) => (&right, &left),
        other => panic!("one claim must acquire and the other must wait: {other:?}"),
    };
    assert_row(&second, owner, false, None).await;
    assert_eq!(
        second
            .reserve(&claim("agreement-race", 5, live))
            .await
            .unwrap(),
        FingerprintMismatch
    );
    assert_malformed(
        second.complete(observer, competing.to_vec()).await,
        STALE_CLAIM,
    );
    assert_row(&second, owner, false, None).await;

    let completed_since = DateTime::from_system_time(SystemTime::now()).to_system_time();
    let (winner, stale) = tokio::join!(
        first.complete(owner, exact.to_vec()),
        second.complete(observer, competing.to_vec())
    );
    winner.unwrap();
    assert_malformed(stale, STALE_CLAIM);
    let saved = assert_row(&second, owner, false, Some(exact)).await;
    let deadline = saved.outcome_deadline.unwrap();
    let retention = owner.outcome_retention();
    assert!((completed_since + retention..=SystemTime::now() + retention).contains(&deadline));
    assert_malformed(second.complete(observer, exact.to_vec()).await, STALE_CLAIM);
    assert_malformed(
        first.complete(owner, competing.to_vec()).await,
        "operation claim already holds a different outcome",
    );
    first.complete(owner, exact.to_vec()).await.unwrap();
    assert_eq!(second.row(owner).await.as_ref(), Some(&saved));
    assert_deadline_edges(&second, owner, Deadline::Outcome, deadline).await;
    let (raced_owner, raced_saved) =
        concurrent_completion_keeps_one_outcome(&first, &second, live).await;
    drop(first);
    drop(second);

    let reopened = open().await;
    assert_eq!(
        reopened.reserve(observer).await.unwrap(),
        Complete(exact.to_vec())
    );
    assert_eq!(
        reopened
            .reserve_detailed(&claim("agreement-race", 5, live))
            .await
            .unwrap(),
        (FingerprintMismatch, false)
    );
    assert_eq!(reopened.row(owner).await.as_ref(), Some(&saved));
    assert_eq!(reopened.row(&raced_owner).await, Some(raced_saved));

    let other_subject = scoped_claim("subject-b", "create-resource", "agreement-race", 5, live);
    let other_operation = scoped_claim("subject-a", "delete-resource", "agreement-race", 5, live);
    assert_eq!(reopened.row(&other_subject).await, None);
    assert_eq!(reopened.row(&other_operation).await, None);
    assert!(
        !reopened
            .deadline_matches(&other_subject, Deadline::Outcome, deadline)
            .await
    );
    assert!(
        !reopened
            .deadline_matches(&other_operation, Deadline::Outcome, deadline)
            .await
    );
    assert_eq!(
        reopened.reserve_detailed(&other_subject).await.unwrap(),
        (Acquired, false)
    );
    let subject_bytes: &[u8] = b"subject-b outcome";
    reopened
        .complete(&other_subject, subject_bytes.to_vec())
        .await
        .unwrap();
    let subject_saved = assert_row(&reopened, &other_subject, false, Some(subject_bytes)).await;
    assert_eq!(
        reopened.reserve_detailed(&other_operation).await.unwrap(),
        (Acquired, false)
    );
    let operation_bytes: &[u8] = b"delete outcome";
    reopened
        .complete(&other_operation, operation_bytes.to_vec())
        .await
        .unwrap();
    let operation_saved =
        assert_row(&reopened, &other_operation, false, Some(operation_bytes)).await;
    assert_eq!(reopened.row(owner).await, Some(saved));

    let missing = claim("agreement-missing", 12, live);
    assert_malformed(
        reopened.complete(&missing, exact.to_vec()).await,
        "operation claim disappeared before completion",
    );
    assert_eq!(reopened.row(&missing).await, None);
    let missing_overflow = claim_with_lease("agreement-missing", 12, live, Duration::MAX);
    assert_malformed(
        reopened.complete(&missing_overflow, exact.to_vec()).await,
        "operation outcome retention overflowed",
    );

    let submillisecond_deadline = expired + Duration::from_micros(875);
    let submillisecond_retention = Duration::from_secs(86_400) + Duration::from_micros(875);
    let unfinished = claim_with_lease(
        "agreement-unfinished",
        7,
        submillisecond_deadline,
        submillisecond_retention,
    );
    let recovery_observer = claim("agreement-unfinished", 7, live);
    let wrong_unfinished = claim("agreement-unfinished", 8, live);
    assert_eq!(reopened.reserve(&unfinished).await.unwrap(), Acquired);
    let stored = assert_row(&reopened, &unfinished, false, None).await;
    assert_eq!(stored.lease_deadline, expired);
    assert_deadline_edges(&reopened, &recovery_observer, Deadline::Lease, expired).await;
    assert!(
        !reopened
            .deadline_matches(&unfinished, Deadline::Outcome, live)
            .await
    );
    assert!(
        !reopened
            .deadline_matches(&wrong_unfinished, Deadline::Lease, expired)
            .await
    );
    assert_eq!(
        reopened.reserve_detailed(&wrong_unfinished).await.unwrap(),
        (FingerprintMismatch, false)
    );
    assert_row(&reopened, &unfinished, false, None).await;
    assert_eq!(
        reopened.reserve_detailed(&recovery_observer).await.unwrap(),
        (RecoveryRequired, false)
    );
    assert!(
        !reopened
            .deadline_matches(&recovery_observer, Deadline::Lease, expired)
            .await
    );
    assert_eq!(
        reopened.reserve_detailed(&recovery_observer).await.unwrap(),
        (RecoveryRequired, false)
    );
    assert_eq!(
        reopened.reserve_detailed(&wrong_unfinished).await.unwrap(),
        (FingerprintMismatch, false)
    );
    assert_malformed(
        reopened
            .complete(&recovery_observer, competing.to_vec())
            .await,
        STALE_CLAIM,
    );
    assert_row(&reopened, &unfinished, true, None).await;
    reopened
        .complete(&unfinished, exact.to_vec())
        .await
        .unwrap();
    let unfinished_saved = assert_row(&reopened, &unfinished, false, Some(exact)).await;
    assert!(
        !reopened
            .deadline_matches(&recovery_observer, Deadline::Lease, expired)
            .await
    );
    assert_eq!(
        reopened.reserve_detailed(&recovery_observer).await.unwrap(),
        (Complete(exact.to_vec()), false)
    );
    assert_malformed(
        reopened.complete(&recovery_observer, exact.to_vec()).await,
        STALE_CLAIM,
    );

    let old = claim_with_lease("agreement-reuse", 9, live, Duration::ZERO);
    assert_eq!(reopened.reserve(&old).await.unwrap(), Acquired);
    reopened.complete(&old, competing.to_vec()).await.unwrap();
    let replacement = claim("agreement-reuse", 9, live);
    assert_eq!(
        reopened.reserve_detailed(&replacement).await.unwrap(),
        (Acquired, true)
    );
    assert_malformed(
        reopened.complete(&old, competing.to_vec()).await,
        STALE_CLAIM,
    );
    assert_row(&reopened, &replacement, false, None).await;
    reopened
        .complete(&replacement, exact.to_vec())
        .await
        .unwrap();
    assert_eq!(
        reopened.reserve_detailed(&old).await.unwrap(),
        (Complete(exact.to_vec()), false)
    );
    let replacement_saved = assert_row(&reopened, &replacement, false, Some(exact)).await;

    let expired_prior = claim_with_lease("agreement-reuse-fp", 9, live, Duration::ZERO);
    assert_eq!(reopened.reserve(&expired_prior).await.unwrap(), Acquired);
    reopened
        .complete(&expired_prior, competing.to_vec())
        .await
        .unwrap();
    let different_fp = claim("agreement-reuse-fp", 11, live);
    assert_eq!(
        reopened.reserve_detailed(&different_fp).await.unwrap(),
        (Acquired, true)
    );
    assert_malformed(
        reopened.complete(&expired_prior, competing.to_vec()).await,
        STALE_CLAIM,
    );
    assert_row(&reopened, &different_fp, false, None).await;
    reopened
        .complete(&different_fp, exact.to_vec())
        .await
        .unwrap();
    let replaced_fp_saved = assert_row(&reopened, &different_fp, false, Some(exact)).await;
    assert_eq!(
        reopened.reserve_detailed(&expired_prior).await.unwrap(),
        (FingerprintMismatch, false)
    );

    let overflow = claim_with_lease("agreement-overflow", 10, live, Duration::MAX);
    assert_eq!(reopened.reserve(&overflow).await.unwrap(), Acquired);
    assert_malformed(
        reopened.complete(&overflow, exact.to_vec()).await,
        "operation outcome retention overflowed",
    );
    let overflow_saved = assert_row(&reopened, &overflow, false, None).await;
    drop(reopened);

    let verified = open().await;
    assert_eq!(verified.row(&unfinished).await, Some(unfinished_saved));
    assert_eq!(verified.row(&replacement).await, Some(replacement_saved));
    assert_eq!(verified.row(&different_fp).await, Some(replaced_fp_saved));
    assert_eq!(verified.row(&overflow).await, Some(overflow_saved));
    assert_eq!(verified.row(&other_subject).await, Some(subject_saved));
    assert_eq!(verified.row(&other_operation).await, Some(operation_saved));
    let overflow_observer = claim("agreement-overflow", 10, live);
    assert_eq!(
        verified.reserve_detailed(&overflow_observer).await.unwrap(),
        (Pending, false)
    );
}

#[tokio::test]
async fn memory_operation_ledger_agreement() {
    let ledger = MemoryLedger::default();
    agreement_cases(async || ledger.clone()).await;
}

#[tokio::test]
#[ignore = "requires the disposable CHRONO_TEST_MONGODB_URI fixture"]
async fn mongo_operation_ledger_agreement() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("ignored test requires the disposable MongoDB fixture");
    assert!(
        uri.starts_with("mongodb://"),
        "a direct MongoDB fixture URI is required"
    );
    let options = ClientOptions::parse(&uri)
        .await
        .unwrap_or_else(|_| panic!("invalid disposable MongoDB fixture URI"));
    assert!(
        options.repl_set_name.is_some()
            && options.direct_connection == Some(true)
            && options.credential.is_none()
            && matches!(
                options.hosts.as_slice(),
                [ServerAddress::Tcp { host, .. }]
                    if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
            ),
        "only an unauthenticated directly connected loopback replica set is supported"
    );

    let database_name = format!("operation_agreement_{}", uuid::Uuid::new_v4().simple());
    let client = Client::with_options(options.clone()).unwrap();
    let database = client.database(&database_name);
    let result = AssertUnwindSafe(async {
        // Keep the expired row until reserve removes it. The existing Mongo
        // fixture tests exercise the separate TTL index.
        database.create_collection(OPERATIONS).await.unwrap();
        agreement_cases(async || {
            // Reopen with a fresh client against the same persisted rows.
            let client = Client::with_options(options.clone()).unwrap();
            MongoLedger::open(client.database(&database_name))
        })
        .await;
    })
    .catch_unwind()
    .await;
    let cleanup = database.drop().await;
    if let Err(panic) = result {
        if cleanup.is_err() {
            eprintln!("operation ledger fixture database cleanup failed");
        }
        resume_unwind(panic);
    }
    cleanup.expect("drop the operation ledger fixture database");
}
