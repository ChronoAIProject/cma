//! Credit checks at the caller's durable admission and stop boundaries.

use async_trait::async_trait;
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{store::SandboxStoreError, Sandbox},
    SubjectId,
};
use mongodb::{error::Result, ClientSession};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub use cma_sandbox_domain::owner_pause;
pub use owner_pause::{CreditStopAction, CreditStopTarget};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditStart {
    Ordinary,
    FreshRuntime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreditObservation {
    pub revision: u64,
    pub restricted_since_revision: Option<u64>,
    pub observed_at_ms: u64,
    pub valid_until_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditRead {
    Cached,
    Refreshed(CreditObservation),
    Unknown,
    Unavailable,
}

/// The outside-transaction result applies only to this payer and request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditPreflight {
    pub payer: SubjectId,
    pub start: CreditStart,
    pub read: CreditRead,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditAdmission {
    Allowed,
    Restricted,
    Unavailable,
}

/// Judge the owner of this stored Sandbox in the transaction of an admission. The application owns the standing.
pub type CheckParentCredit<S> =
    for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a Sandbox,
        Option<&'a CreditPreflight>,
    ) -> BoxFuture<'a, Result<std::result::Result<(), SandboxStoreError>>>;

/// The standing read before a transaction, with the check that judges it inside.
pub struct ParentCredit<'a, S> {
    pub preflight: Option<&'a CreditPreflight>,
    pub check: CheckParentCredit<S>,
}

/// The composition supplies the standing owner. A caller holds its own transaction.
#[async_trait]
pub trait OwnerCreditStanding: Send + Sync {
    /// The configured Sandbox billing service for credit-stop actions.
    // formal: no decision — The default supplies no configured stop service.
    fn credit_stop_service(&self) -> Option<&str> {
        None
    }

    /// Refresh outside the transaction when required by the action or cache.
    async fn preflight(&self, payer: &SubjectId, start: CreditStart) -> Result<CreditPreflight>;

    /// Read standing on the caller's session. The payer is the one read from
    /// the target in this transaction. Do not contact NyxID or write standing.
    async fn read_admission_in_session(
        &self,
        session: &mut ClientSession,
        payer: &SubjectId,
        preflight: &CreditPreflight,
        now_ms: u64,
    ) -> Result<CreditAdmission>;

    /// Obtain fresh restricted evidence outside the caller's transaction.
    async fn refresh_restriction(&self, payer: &SubjectId) -> Result<Option<CreditObservation>>;

    /// Conditionally write the payer row before the caller stages the exact
    /// target on this same session. A false result permits no target write.
    async fn fence_credit_stop_in_session(
        &self,
        session: &mut ClientSession,
        payer: &SubjectId,
        restricted: CreditObservation,
        target: &CreditStopTarget,
        now_ms: u64,
    ) -> Result<bool>;
}
