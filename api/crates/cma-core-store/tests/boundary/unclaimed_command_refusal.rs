use cma_core_store::unclaimed_command_refusal::{commit, filter, rules::*};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use mongodb::bson::{doc, Bson};

#[test]
fn admitted_revive_owns_the_refusal() {
    assert!(revive_custody(true, true));
    assert!(!revive_custody(false, true));
    assert!(!revive_custody(true, false));
    assert!(!revive_custody(false, false));
}

#[test]
fn refusal_requires_the_exact_retained_receipt_and_key() {
    assert!(refusal_identity(true, ExpectedKey("key"), StoredKey("key")));
    assert!(!refusal_identity(
        false,
        ExpectedKey("key"),
        StoredKey("key")
    ));
    assert!(!refusal_identity(
        true,
        ExpectedKey("key"),
        StoredKey("other")
    ));
}

#[test]
fn refusal_filter_keeps_the_old_signed_revision() {
    assert_eq!(
        filter("cmd", 9).unwrap(),
        doc! {"_id": "cmd", "revision": Bson::Int64(9)}
    );
    assert!(matches!(
        filter("cmd", i64::MAX as u64 + 1),
        Err(CommandLedgerError::Invalid)
    ));
}

#[tokio::test]
async fn only_a_persisted_refusal_releases_budget() {
    use RefusalWrite::{Parent, ReleaseBudget, Source};

    let mut writes = Vec::new();
    commit(&mut writes, |writes, step| async move {
        writes.push(step);
        Ok::<_, &str>(writes)
    })
    .await
    .unwrap();
    assert_eq!(writes, [Parent, Source, ReleaseBudget]);

    let mut writes = Vec::new();
    let stale = commit(&mut writes, |writes, step| async move {
        let refused = step == Source;
        writes.push(step);
        if refused {
            Err("source revision changed")
        } else {
            Ok(writes)
        }
    })
    .await;
    assert_eq!(stale, Err("source revision changed"));
    assert_eq!(writes, [Parent, Source]);
}
