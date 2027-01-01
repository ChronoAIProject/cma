//! The standing of an owner, as an application lends it to the admissions of the core store.
use super::{agent_reuse::fixture, history_log::HistoryLog, mongo_peer::found};
use cma_core_store::credit_standing::{CreditPreflight, CreditRead, CreditStart};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{store::SandboxStoreError, Sandbox},
    SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    error::Result,
    ClientSession,
};

type Judgment = std::result::Result<(), SandboxStoreError>;

/// The command of a check with a preflight, and the one of a check without it.
pub(super) const CHECKED: &str = "find credit";
pub(super) const UNREAD: &str = "find unread_credit";

pub(super) fn preflight() -> CreditPreflight {
    CreditPreflight {
        payer: SubjectId("owner".into()),
        start: CreditStart::Ordinary,
        read: CreditRead::Unknown,
    }
}

/// A standing that admits every owner and reads nothing.
pub(super) fn funded<'a, S>(
    _: &'a S,
    _: &'a mut ClientSession,
    _: &'a Sandbox,
    _: Option<&'a CreditPreflight>,
) -> BoxFuture<'a, Result<Judgment>> {
    Box::pin(async { Ok(Ok(())) })
}

/// A standing that reads one row in the session of the admission. A stored row restricts the owner.
pub(super) fn judged<'a>(
    log: &'a HistoryLog,
    session: &'a mut ClientSession,
    sandbox: &'a Sandbox,
    given: Option<&'a CreditPreflight>,
) -> BoxFuture<'a, Result<Judgment>> {
    let name = match given {
        Some(given) => {
            assert_eq!(given, &preflight());
            "credit"
        }
        None => "unread_credit",
    };
    let owner = doc! {"_id": sandbox.owner.as_str()};
    Box::pin(async move {
        let row = fixture(log, name).find_one(owner).session(session).await?;
        Ok(match row {
            Some(_) => Err(SandboxStoreError::CreditRestricted),
            None => Ok(()),
        })
    })
}

/// The reply that restricts the owner, or the one that does not.
pub(super) fn standing(command: &str, restricted: bool) -> Document {
    let collection = command.strip_prefix("find ").unwrap();
    let rows = restricted.then(|| doc! {"_id": "restricted"});
    found(&doc! {"find": collection}, rows.into_iter().collect()).unwrap()
}
