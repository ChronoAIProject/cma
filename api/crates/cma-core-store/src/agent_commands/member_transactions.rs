//! Open a command transaction under the permission of its member, and read back what an unknown commit wrote.

use std::future::Future;

use layer2_core::{ids::AgentId, sandbox::agent_io::CommandLedgerError};
use mongodb::bson::Timestamp;

use crate::{
    agent_log_segments::terminal::Receipt,
    transaction_terminal::guarded::{AdmittedTransaction, GuardedSession},
};

/// A session with the permit that its writes need, if they need one.
pub type OpenedSession = (GuardedSession, Option<AdmittedTransaction>);

/// What the application knows about the members of the Agent Manager.
pub trait MemberTransactions: Sync {
    /// The member whose permission a write to this Agent needs here.
    fn owner_member(&self, agent: &AgentId) -> Option<String>;

    /// Open a session, with the member's permit when a member is named.
    fn open_session<'a>(
        &'a self,
        member: Option<&'a str>,
        operation: &'static str,
    ) -> impl Future<Output = Result<OpenedSession, CommandLedgerError>> + Send + 'a;

    /// Whether the rows of this receipt are stored since the given time.
    fn receipt_is_stored<'a>(
        &'a self,
        receipt: Option<&'a Receipt>,
        at: Option<Timestamp>,
    ) -> impl Future<Output = Result<bool, CommandLedgerError>> + Send + 'a;
}
