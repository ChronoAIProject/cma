use super::{
    legacy_receipts::sandbox,
    played_server::{self, page, refused, sent},
    retirement_archive_original::{archived, READERS},
};
use cma_core_store::{
    retirement_archive::{original::OriginalReaders, removal::*, removal_rules::*},
    sandbox_transactions::ApplyError,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use layer2_core::{
    sandbox::{store::SandboxStoreError, SandboxStatus},
    SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use std::sync::Mutex;

const DEADLINE: &str = "2026-01-02T00:00:00Z";
const EARLY: &str = "2026-01-01T23:59:59.999Z";

fn lease(kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        "retire-one".into(),
        kind,
        "manager".into(),
        1_767_225_600_000,
    )
    .unwrap()
}

fn retired() -> RetiredRow {
    RetiredRow {
        status: SandboxStatus::Retired,
        lease: Some(lease(MajorOpKind::RetireSandbox)),
        purge_after: Some(DEADLINE.into()),
        row: doc! {"_id": "sbx_archive", "record": {"lifecycle": {}}},
    }
}

/// The application's steps. They name themselves and answer once.
struct Steps {
    row: Mutex<Option<RetiredRow>>,
    settled: bool,
    asked: Mutex<Vec<&'static str>>,
}

impl RemovalPort for Steps {
    const READERS: OriginalReaders = READERS;

    async fn retired_row(
        &self,
        retirement: &Retirement<'_>,
        _: &mut ClientSession,
    ) -> Result<Option<RetiredRow>, ApplyError> {
        assert_eq!(retirement.owner.as_str(), "owner");
        self.asked.lock().unwrap().push("row");
        Ok(self.row.lock().unwrap().take())
    }

    async fn debts_settled(
        &self,
        retirement: &Retirement<'_>,
        (row, lease): (&Document, &ActiveOpLease),
        _: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        assert_eq!(row.get_str("_id").unwrap(), retirement.sandbox.as_str());
        assert_eq!(lease.op_id, retirement.operation);
        self.asked.lock().unwrap().push("debts");
        Ok(self.settled)
    }
}

/// Ask with this stored fence and row, and name the steps that were reached.
async fn ask(
    fence: Document,
    row: Option<RetiredRow>,
    settled: bool,
    now: Option<&str>,
) -> (Result<bool, String>, Vec<&'static str>) {
    let (client, server) = played_server::start().await;
    server.lock().unwrap().find("sandboxes", fence);
    let parents = client
        .database(played_server::DATABASE)
        .collection("sandboxes");
    let steps = Steps {
        row: Mutex::new(row),
        settled,
        asked: Mutex::default(),
    };
    let (id, owner) = (SandboxId("sbx_archive".into()), SubjectId("owner".into()));
    let retirement = Retirement {
        sandbox: &id,
        owner: &owner,
        operation: "retire-one",
        fence: 5,
    };
    let mut session = client.start_session().await.unwrap();
    let answer = removal_allowed(&parents, &steps, &retirement, now, &mut session).await;
    assert_eq!(sent(&server), ["find sandboxes"]);
    let answer = answer.map_err(|error| match error {
        ApplyError::Domain(SandboxStoreError::Corrupt(text)) => text,
        ApplyError::Domain(error) => panic!("{error:?}"),
        ApplyError::Driver(_) => "driver".into(),
    });
    (answer, steps.asked.into_inner().unwrap())
}

fn held(fence: i64) -> Document {
    page(vec![
        doc! {"_id": "sbx_archive", "op_lease": {"op_fence": fence}, "status": "retired"},
    ])
}

#[tokio::test]
async fn a_removal_asks_in_one_order() {
    let all = ["row", "debts"];
    for now in [None, Some(DEADLINE)] {
        let allowed = ask(held(5), Some(retired()), true, now).await;
        assert_eq!(allowed, (Ok(true), all.to_vec()));
    }
    let open = ask(held(5), Some(retired()), false, None).await;
    assert_eq!(open, (Ok(false), all.to_vec()));
    // Another holder of the row ends the check before the row is read.
    for fence in [held(6), held(4), page(vec![])] {
        let stale = ask(fence, Some(retired()), true, None).await;
        assert_eq!(stale, (Ok(false), vec![]));
    }
    let driver = ask(refused(), Some(retired()), true, None).await;
    assert_eq!(driver, (Err("driver".into()), vec![]));
    let gone = ask(held(5), None, true, None).await;
    assert_eq!(gone, (Ok(false), vec!["row"]));
}

#[tokio::test]
async fn an_unfinished_retirement_never_reaches_its_debts() {
    let changed = |change: fn(&mut RetiredRow)| {
        let mut row = retired();
        change(&mut row);
        Some(row)
    };
    let rows = [
        changed(|row| row.lease = None),
        changed(|row| row.lease = Some(lease(MajorOpKind::PauseSandbox))),
        changed(|row| row.lease.as_mut().unwrap().op_id = "retire-two".into()),
        changed(|row| row.status = SandboxStatus::Retiring),
        changed(|row| row.row = archived(true).row),
    ];
    for row in rows {
        assert_eq!(
            ask(held(5), row, true, None).await,
            (Ok(false), vec!["row"])
        );
    }
    let early = ask(held(5), Some(retired()), true, Some(EARLY)).await;
    assert_eq!(early, (Ok(false), vec!["row"]));
    // A caller without a time has answered for the deadline, but the row must still name one.
    let missing = changed(|row| row.purge_after = None);
    let text = "retirement deadline is missing";
    assert_eq!(
        ask(held(5), missing, true, None).await,
        (Err(text.into()), vec!["row"])
    );
    let unreadable = changed(|row| row.purge_after = Some("soon".into()));
    assert!(ask(held(5), unreadable, true, None).await.0.is_err());
    let now = ask(held(5), Some(retired()), true, Some("now")).await;
    assert!(now.0.is_err());
}

#[test]
fn only_the_operation_that_retired_a_sandbox_removes_it() {
    use MajorOpKind::{PauseSandbox, RetireSandbox};
    let done = |lease, status| retirement_done(lease, "one", status);
    assert!(done(Some((RetireSandbox, "one")), SandboxStatus::Retired));
    for lease in [
        None,
        Some((RetireSandbox, "two")),
        Some((PauseSandbox, "one")),
    ] {
        assert!(!done(lease, SandboxStatus::Retired));
    }
    for status in [
        SandboxStatus::Retiring,
        SandboxStatus::Active,
        SandboxStatus::Paused,
    ] {
        assert!(!done(Some((RetireSandbox, "one")), status));
    }
}

#[test]
fn data_is_kept_until_its_deadline() {
    assert!(retention_over(None, i64::MAX));
    assert!(retention_over(Some(7), 7));
    assert!(retention_over(Some(8), 7));
    assert!(!retention_over(Some(6), 7));
}

#[test]
fn a_retirement_is_confirmed_only_by_its_own_row() {
    let mut row = sandbox("sbx_archive");
    row.status = SandboxStatus::Retired;
    row.purge_after = Some(DEADLINE.into());
    let lease = lease(MajorOpKind::RetireSandbox);
    let (id, owner) = (row.id.clone(), row.owner.clone());
    let sent = Retirement {
        sandbox: &id,
        owner: &owner,
        operation: "retire-one",
        fence: lease.op_fence,
    };
    assert_eq!(
        sent.stored_end(DEADLINE).unwrap(),
        doc! {
            "_id": "sbx_archive", "owner": owner.as_str(), "status": "retired",
            "op_lease.op_id": "retire-one",
            "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap(),
            "purge_after": DEADLINE,
        }
    );
    assert!(sent.confirm(&row, &lease, DEADLINE).is_ok());
    let refuse = |change: fn(&mut layer2_core::sandbox::Sandbox, &mut ActiveOpLease)| {
        let (mut row, mut lease) = (row.clone(), lease.clone());
        change(&mut row, &mut lease);
        matches!(
            sent.confirm(&row, &lease, DEADLINE),
            Err(SandboxStoreError::Corrupt(text))
                if text == "retirement publication disagrees with the committed parent"
        )
    };
    assert!(refuse(|row, _| row.id = SandboxId("sbx_other".into())));
    assert!(refuse(|row, _| row.owner = SubjectId("other".into())));
    assert!(refuse(|row, _| row.status = SandboxStatus::Retiring));
    assert!(refuse(|row, _| row.purge_after = None));
    assert!(refuse(|row, _| row.purge_after = Some(EARLY.into())));
    assert!(refuse(|_, lease| lease.op_id = "retire-two".into()));
    assert!(refuse(|_, lease| lease.op_fence += 1));
    let beyond = Retirement {
        fence: u64::MAX,
        ..sent
    };
    assert!(matches!(
        beyond.stored_end(DEADLINE),
        Err(SandboxStoreError::Corrupt(_))
    ));
}
