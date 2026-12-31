use std::{collections::VecDeque, sync::Mutex};

use bson::{doc, Document};
use cma_sandbox_ops::{
    outbox_custody::{
        claimed_custody_write_route, settle_custody, unlinked_supplement, CustodySettlement,
        OutboxCustodyPort,
    },
    outbox_custody_rules::{
        CustodyCommit, CustodyInvalidPayload, CustodyStageAbort, CustodyWriteRoute,
    },
};
use cma_types::{CompensationDebtKind, OutboxStatus};

type Fault = &'static str;
type Debt = (CompensationDebtKind, bool);

struct Recorder {
    calls: Mutex<Vec<&'static str>>,
    commits: Mutex<VecDeque<CustodyCommit<Fault>>>,
    found: bool,
    debt: Debt,
    stage_results: Mutex<VecDeque<Result<u64, Fault>>>,
    abort: Result<(), Fault>,
    parent: bool,
    sealed: bool,
    lineage: bool,
    fence: u64,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            calls: Mutex::default(),
            commits: Mutex::new(VecDeque::from([CustodyCommit::Confirmed])),
            found: false,
            debt: (CompensationDebtKind::HomeStorageRelease, false),
            stage_results: Mutex::new(VecDeque::from([Ok(1)])),
            abort: Ok(()),
            parent: true,
            sealed: true,
            lineage: false,
            fence: 1,
        }
    }
}

impl Recorder {
    fn record(&self, call: &'static str) {
        self.calls.lock().unwrap().push(call);
    }
}

#[async_trait::async_trait]
impl OutboxCustodyPort for Recorder {
    type Transaction = u32;
    type Claim = &'static str;
    type Debt = Debt;
    type Error = Fault;

    async fn wait_before_attempt(&self, _: usize) {
        self.record("delay");
    }

    async fn begin(&self) -> Result<u32, Fault> {
        self.record("begin");
        Ok(17)
    }

    async fn commit(&self, tx: &mut u32) -> CustodyCommit<Fault> {
        assert_eq!(*tx, 17);
        self.record("commit");
        self.commits.lock().unwrap().pop_front().unwrap()
    }

    async fn abort(&self, tx: &mut u32) -> Result<(), Fault> {
        assert_eq!(*tx, 17);
        self.record("abort");
        self.abort
    }

    async fn readback(&self, claim: &&'static str, evidence: &str) -> Result<bool, Fault> {
        assert_eq!((*claim, evidence), ("original revision", "absence-proof"));
        self.record("readback");
        Ok(self.found)
    }

    async fn claimed_row(
        &self,
        tx: &mut u32,
        filter: &Document,
    ) -> Result<Option<Document>, Fault> {
        assert_eq!(*tx, 17);
        assert_eq!(
            filter,
            &doc! {"_id": "guarded-row", "claim_revision": 2_i64}
        );
        self.record("load");
        Ok(Some(if self.lineage {
            doc! {"retirement_credential_supplement": null}
        } else {
            doc! {}
        }))
    }

    fn candidate(&self, _: &Document) -> Result<Debt, Fault> {
        self.record("decode");
        Ok(self.debt)
    }

    fn kind(&self, debt: &Debt) -> CompensationDebtKind {
        debt.0
    }

    fn invalid_payload(&self, debt: &Debt) -> bool {
        debt.1
    }

    async fn mark_failed_home_released(&self, tx: &mut u32, _: &Debt) -> Result<(), Fault> {
        assert_eq!(*tx, 17);
        self.record("home");
        Ok(())
    }

    async fn credential_parent(&self, tx: &mut u32, _: &Debt) -> Result<Option<Document>, Fault> {
        assert_eq!(*tx, 17);
        self.record("parent");
        Ok(self.parent.then(Document::new))
    }

    async fn supplemental_parent(&self, _: &Debt) -> Result<Option<Document>, Fault> {
        self.record("supplement parent");
        Ok(self.parent.then(Document::new))
    }

    fn authorizes_credential(&self, parent: Option<&Document>, _: &Debt) -> bool {
        self.record("seal");
        parent.is_some() && self.sealed
    }

    async fn fence_credential_parent(&self, tx: &mut u32, _: &Debt) -> Result<u64, Fault> {
        assert_eq!(*tx, 17);
        self.record("fence");
        Ok(self.fence)
    }

    async fn finalize_credential(&self, tx: &mut u32, _: &Debt) -> Result<(), Fault> {
        assert_eq!(*tx, 17);
        self.record("finalize");
        Ok(())
    }

    async fn write_settlement(
        &self,
        tx: &mut u32,
        filter: &Document,
        update: &Document,
    ) -> Result<u64, Fault> {
        assert_eq!(*tx, 17);
        assert_eq!(
            filter,
            &doc! {"_id": "guarded-row", "claim_revision": 2_i64}
        );
        assert_eq!(
            update,
            &doc! {"$set": {"settlement": {"evidence_id": "absence-proof"}}}
        );
        self.record("write");
        self.stage_results.lock().unwrap().pop_front().unwrap()
    }

    fn abort_observation(&self, error: Fault, retry: bool) -> CustodyStageAbort<Fault> {
        match error {
            "superseded" => CustodyStageAbort::Superseded,
            "transient" if retry => CustodyStageAbort::Transient(error),
            _ => CustodyStageAbort::Failed(error),
        }
    }

    fn invalid_payload_error(&self, changed: CustodyInvalidPayload) -> Fault {
        match changed {
            CustodyInvalidPayload::Home => "changed Home",
            CustodyInvalidPayload::Credential => "changed credential",
        }
    }

    fn invalid_evidence(&self) -> Fault {
        "invalid evidence"
    }

    fn exhausted(&self) -> Fault {
        "no remaining attempt"
    }

    fn superseded(&self) -> Fault {
        "superseded"
    }
}

async fn settle(port: &Recorder, budget: usize) -> Result<CustodySettlement, Fault> {
    settle_custody(
        port,
        &doc! {"_id": "guarded-row", "claim_revision": 2_i64},
        &doc! {"$set": {"settlement": {"evidence_id": "absence-proof"}}},
        &"original revision",
        budget,
    )
    .await
}

#[tokio::test]
async fn custody_preserves_abort_retry_and_exact_unknown_readback() {
    for (status, kind, caller, want) in [
        (
            OutboxStatus::Settled,
            "home_storage_release",
            true,
            CustodyWriteRoute::CallerTransaction,
        ),
        (
            OutboxStatus::Settled,
            "credential_revoke",
            false,
            CustodyWriteRoute::StartCustody,
        ),
        (
            OutboxStatus::Pending,
            "home_storage_release",
            true,
            CustodyWriteRoute::Ordinary,
        ),
        (
            OutboxStatus::Settled,
            "pool_claim_cleanup",
            true,
            CustodyWriteRoute::Ordinary,
        ),
    ] {
        assert_eq!(
            claimed_custody_write_route(status, &doc! {"kind": kind}, caller),
            want
        );
    }
    assert_eq!(
        claimed_custody_write_route(OutboxStatus::Settled, &doc! {"kind": 42}, false),
        CustodyWriteRoute::Ordinary,
    );
    for (found, expected) in [
        (false, Err("unknown commit")),
        (true, Ok(CustodySettlement::Applied)),
    ] {
        let port = Recorder {
            commits: Mutex::new(VecDeque::from([
                CustodyCommit::Retry("confirmed retry"),
                CustodyCommit::Unknown("unknown commit"),
            ])),
            stage_results: Mutex::new(VecDeque::from([Err("transient"), Ok(1), Ok(1)])),
            found,
            ..Recorder::default()
        };
        assert_eq!(settle(&port, 3).await, expected);
        assert_eq!(
            port.calls.into_inner().unwrap(),
            [
                "delay", "begin", "load", "decode", "home", "write", "abort", "delay", "begin",
                "load", "decode", "home", "write", "commit", "delay", "begin", "load", "decode",
                "home", "write", "commit", "readback"
            ]
        );
    }

    let invalid = Recorder {
        debt: (CompensationDebtKind::HomeStorageRelease, true),
        ..Recorder::default()
    };
    assert_eq!(settle(&invalid, 1).await, Err("changed Home"));
    assert_eq!(
        invalid.calls.into_inner().unwrap(),
        ["delay", "begin", "load", "decode", "abort"]
    );

    let last = Recorder {
        stage_results: Mutex::new(VecDeque::from([Err("transient")])),
        ..Recorder::default()
    };
    assert_eq!(settle(&last, 1).await, Err("transient"));
    assert_eq!(
        last.calls.into_inner().unwrap(),
        ["delay", "begin", "load", "decode", "home", "write", "abort"]
    );

    let failed_abort = Recorder {
        stage_results: Mutex::new(VecDeque::from([Ok(0)])),
        abort: Err("abort failure"),
        ..Recorder::default()
    };
    assert_eq!(settle(&failed_abort, 2).await, Err("abort failure"));
}

#[tokio::test]
async fn custody_fences_the_existing_parent_before_credential_finalization() {
    let credential = (CompensationDebtKind::CredentialRevoke, false);
    for (lineage, parent, sealed, fence, result, tail) in [
        (
            true,
            true,
            false,
            1,
            CustodySettlement::Applied,
            vec!["fence", "finalize", "write", "commit"],
        ),
        (
            true,
            true,
            true,
            2,
            CustodySettlement::Superseded,
            vec!["fence", "abort"],
        ),
        (
            true,
            false,
            true,
            1,
            CustodySettlement::Superseded,
            vec!["abort"],
        ),
        (
            false,
            true,
            true,
            1,
            CustodySettlement::Applied,
            vec!["seal", "fence", "finalize", "write", "commit"],
        ),
        (
            false,
            false,
            false,
            1,
            CustodySettlement::Applied,
            vec!["seal", "write", "commit"],
        ),
    ] {
        let port = Recorder {
            debt: credential,
            lineage,
            parent,
            sealed,
            fence,
            ..Recorder::default()
        };
        assert_eq!(settle(&port, 2).await, Ok(result));
        let mut plan = vec!["delay", "begin", "load", "decode", "parent"];
        plan.extend(tail);
        assert_eq!(port.calls.into_inner().unwrap(), plan);
    }

    let no_seal = Recorder {
        sealed: false,
        ..Recorder::default()
    };
    assert_eq!(
        unlinked_supplement(&no_seal, &doc! {}, &credential).await,
        Ok(false)
    );
    assert_eq!(
        unlinked_supplement(
            &no_seal,
            &doc! {"retirement_credential_supplement": null},
            &credential
        )
        .await,
        Ok(true)
    );
    assert_eq!(
        no_seal.calls.into_inner().unwrap(),
        ["supplement parent", "seal"]
    );
}
