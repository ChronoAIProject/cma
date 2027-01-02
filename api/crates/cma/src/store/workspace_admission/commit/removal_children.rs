//! Bind the current collections and Agent readers to the Core Store removal victims.

use super::{ApplyError, MongoSandboxStore, Workspace};
use crate::store::{
    agent_control_lineage::has_settled_agent_delete,
    agent_control_transaction::delete::claimed_delete_receipt_matches, agents::read_agent,
};
pub(in crate::store) use cma_core_store::workspace_removal_children::RemovalChildren;
use cma_core_store::workspace_removal_children::{
    parse_claimed_removal_children as parse_claimed, read_claimed_removal_children as read_claimed,
    read_removal_children as read,
};
use mongodb::{bson::Document, ClientSession};

// formal: no decision — Bind the existing Worktree and Agent collections and readers to the caller session.
pub(in crate::store) async fn read_removal_children(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    tx: &mut ClientSession,
) -> Result<RemovalChildren, ApplyError> {
    read(
        &store.worktrees,
        &store.agents,
        workspace,
        tx,
        read_agent,
        has_settled_agent_delete,
    )
    .await
}

// formal: no decision — Bind the stored Worktree and Agent readers to the current claimed removal session.
pub(in crate::store) async fn read_claimed_removal_children(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    tx: &mut ClientSession,
) -> Result<RemovalChildren, ApplyError> {
    read_claimed(
        &store.worktrees,
        &store.agents,
        workspace,
        tx,
        read_agent,
        claimed_delete_receipt_matches,
    )
    .await
}

// formal: no decision — Bind the original readers to the claimed rows from the caller session.
pub(in crate::store) fn parse_claimed_removal_children(
    workspace: &Workspace,
    trees: Vec<Document>,
    agents: Vec<Document>,
) -> Result<RemovalChildren, ApplyError> {
    parse_claimed(
        workspace,
        trees,
        agents,
        read_agent,
        claimed_delete_receipt_matches,
    )
}

#[cfg(test)]
mod tests;
