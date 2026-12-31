use cma_sandbox_ops::retired_purge::{run, RetiredPurgePage, RetiredPurgePort};
use cma_sandbox_ops::retired_purge_rules::{
    remember_purge_failure, retired_purge_count, PurgeFailure, RetiredPurgeOutcome,
};
use layer2_core::agent_ownership::{ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::store::{SandboxStoreError, WorkAuthority, WorkLeaseGrant};
use layer2_core::sandbox::Sandbox;
use layer2_core::{seconds_from_rfc3339, SandboxId};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const AT: &str = "1970-01-01T00:00:00Z";

fn id(name: &str) -> SandboxId {
    SandboxId(name.into())
}

fn scope() -> WorkScope<'static> {
    WorkScope {
        member_instance_id: "member-9",
        protocol: 1,
        buckets: &[17],
        placement_revision: 6,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Call {
    List(Option<String>),
    Placement(String),
    Reserve(String),
    Claim(String),
    Renew(String),
    Purge(String),
}

struct RecordingPort {
    cases: &'static [&'static str],
    record: Mutex<Vec<Call>>,
}

impl RecordingPort {
    fn new(cases: &'static [&'static str]) -> Self {
        Self {
            cases,
            record: Mutex::default(),
        }
    }

    fn add(&self, call: Call) {
        self.record.lock().unwrap().push(call);
    }
}

#[async_trait::async_trait]
impl RetiredPurgePort for RecordingPort {
    type Row = SandboxId;
    type Reservation<'a> = &'a SandboxId;

    async fn due(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
        now: &str,
    ) -> Result<RetiredPurgePage<Self::Row>, SandboxStoreError> {
        assert_eq!(scope.member_instance_id, "member-9");
        assert_eq!(scope.placement_revision, 6);
        assert_eq!(limit, 10);
        assert_eq!(now, AT);
        self.add(Call::List(after.map(|cursor| cursor.after.0.clone())));
        Ok(match after {
            None => RetiredPurgePage {
                rows: self.cases.iter().map(|name| id(name)).collect(),
                next: Some(ScopedCursor {
                    after: id("cursor-from-store"),
                    placement_revision: 6,
                }),
            },
            Some(_) => RetiredPurgePage {
                rows: Vec::new(),
                next: None,
            },
        })
    }

    fn identity(row: &Self::Row) -> (&SandboxId, u16) {
        (row, 17)
    }

    fn placement_accepts(&self, candidate: &ScopedCandidate<SandboxId>) -> bool {
        assert_eq!(candidate.id, candidate.sandbox_id);
        assert_eq!(candidate.shard_id, 17);
        assert_eq!(candidate.placement_revision, 6);
        let mut record = self.record.lock().unwrap();
        let moved = candidate.id.as_str() == "placement-moved"
            && record.contains(&Call::Claim(candidate.id.0.clone()));
        record.push(Call::Placement(candidate.id.0.clone()));
        candidate.id.as_str() != "foreign-placement" && !moved
    }

    fn reserve<'a>(&'a self, sandbox: &'a SandboxId) -> Option<Self::Reservation<'a>> {
        self.add(Call::Reserve(sandbox.0.clone()));
        (sandbox.as_str() != "locally-occupied").then_some(sandbox)
    }

    async fn claim(
        &self,
        row: &Self::Row,
        holder: &str,
        now: &str,
        expires_at: &str,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        assert_eq!(holder, "member-9");
        assert_eq!(
            seconds_from_rfc3339(expires_at).unwrap() - seconds_from_rfc3339(now).unwrap(),
            15
        );
        self.add(Call::Claim(row.0.clone()));
        match row.as_str() {
            "claim-lost" => Err(SandboxStoreError::Conflict),
            "claim-absent" => Ok(None),
            "first-failure" => Err(SandboxStoreError::Unavailable("first failure".into())),
            _ => {
                let (mut sandbox, _) = super::runtime_authority_fixture();
                sandbox.id = row.clone();
                Ok(Some(sandbox))
            }
        }
    }

    async fn renew(
        &self,
        claimed: &Sandbox,
        now: &str,
        expires_at: &str,
    ) -> Result<Option<WorkLeaseGrant>, SandboxStoreError> {
        assert_eq!(
            seconds_from_rfc3339(expires_at).unwrap() - seconds_from_rfc3339(now).unwrap(),
            15
        );
        self.add(Call::Renew(claimed.id.0.clone()));
        Ok(
            (claimed.id.as_str() != "renewal-lost").then(|| WorkLeaseGrant {
                expires_at: expires_at.into(),
                valid_for: Duration::from_secs(15),
            }),
        )
    }

    async fn purge(
        &self,
        sandbox: &SandboxId,
        revision: u64,
        at: &str,
    ) -> Result<RetiredPurgeOutcome, SandboxStoreError> {
        assert_eq!(revision, 7);
        assert_eq!(at, AT);
        assert!(WorkAuthority::active());
        self.add(Call::Purge(sandbox.0.clone()));
        match sandbox.as_str() {
            "deferred" => Ok(RetiredPurgeOutcome::Deferred),
            "already-absent" => Err(SandboxStoreError::NotFound),
            "later-failure" => Err(SandboxStoreError::Unavailable("later failure".into())),
            _ => Ok(RetiredPurgeOutcome::Purged),
        }
    }
}

#[tokio::test]
async fn claims_and_renews_in_order_and_preserves_the_page_cursor() {
    let port = RecordingPort::new(&[
        "foreign-placement",
        "locally-occupied",
        "claim-lost",
        "claim-absent",
        "placement-moved",
        "renewal-lost",
        "purged",
        "deferred",
        "already-absent",
    ]);
    let cursor = tokio::sync::Mutex::new(Some(ScopedCursor {
        after: id("obsolete-cursor"),
        placement_revision: 5,
    }));
    // Production schedules this future on Tokio's multithreaded executor.
    fn assert_send(_: impl Send) {}
    assert_send(run(&port, &cursor, &scope(), 10, SystemTime::UNIX_EPOCH));
    assert_eq!(
        run(&port, &cursor, &scope(), 10, SystemTime::UNIX_EPOCH).await,
        Ok(1)
    );
    assert_eq!(
        run(&port, &cursor, &scope(), 10, SystemTime::UNIX_EPOCH).await,
        Ok(0)
    );
    assert!(cursor.lock().await.is_none());
    use Call::*;
    assert_eq!(
        *port.record.lock().unwrap(),
        [
            List(None),
            Placement("foreign-placement".into()),
            Placement("locally-occupied".into()),
            Reserve("locally-occupied".into()),
            Placement("claim-lost".into()),
            Reserve("claim-lost".into()),
            Claim("claim-lost".into()),
            Placement("claim-absent".into()),
            Reserve("claim-absent".into()),
            Claim("claim-absent".into()),
            Placement("placement-moved".into()),
            Reserve("placement-moved".into()),
            Claim("placement-moved".into()),
            Placement("placement-moved".into()),
            Placement("renewal-lost".into()),
            Reserve("renewal-lost".into()),
            Claim("renewal-lost".into()),
            Placement("renewal-lost".into()),
            Renew("renewal-lost".into()),
            Placement("purged".into()),
            Reserve("purged".into()),
            Claim("purged".into()),
            Placement("purged".into()),
            Renew("purged".into()),
            Purge("purged".into()),
            Placement("deferred".into()),
            Reserve("deferred".into()),
            Claim("deferred".into()),
            Placement("deferred".into()),
            Renew("deferred".into()),
            Purge("deferred".into()),
            Placement("already-absent".into()),
            Reserve("already-absent".into()),
            Claim("already-absent".into()),
            Placement("already-absent".into()),
            Renew("already-absent".into()),
            Purge("already-absent".into()),
            List(Some("cursor-from-store".into())),
        ]
    );
}

#[tokio::test]
async fn returns_the_first_unexpected_error_after_visiting_the_page() {
    let port = RecordingPort::new(&["first-failure", "later-failure", "purged"]);
    let cursor = tokio::sync::Mutex::new(None);
    assert_eq!(
        run(&port, &cursor, &scope(), 10, SystemTime::UNIX_EPOCH).await,
        Err(SandboxStoreError::Unavailable("first failure".into()))
    );
    use Call::*;
    assert_eq!(
        *port.record.lock().unwrap(),
        [
            List(None),
            Placement("first-failure".into()),
            Reserve("first-failure".into()),
            Claim("first-failure".into()),
            Placement("later-failure".into()),
            Reserve("later-failure".into()),
            Claim("later-failure".into()),
            Placement("later-failure".into()),
            Renew("later-failure".into()),
            Purge("later-failure".into()),
            Placement("purged".into()),
            Reserve("purged".into()),
            Claim("purged".into()),
            Placement("purged".into()),
            Renew("purged".into()),
            Purge("purged".into()),
        ]
    );
}

#[test]
fn retired_purge_count_rule() {
    assert_eq!(retired_purge_count(RetiredPurgeOutcome::Purged), 1);
    assert_eq!(retired_purge_count(RetiredPurgeOutcome::Deferred), 0);
}

#[test]
fn remember_purge_failure_rule() {
    assert!(remember_purge_failure(PurgeFailure::Other, false));
    assert!(!remember_purge_failure(PurgeFailure::Other, true));
    assert!(!remember_purge_failure(PurgeFailure::NotFound, false));
    assert!(!remember_purge_failure(PurgeFailure::Conflict, false));
}
