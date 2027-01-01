//! Read bounded pages of members and Sandbox owners for operator observations.
//!
//! These reads grant no authority. Every failure is one plain refusal.

use super::*;
use crate::agent_ownership::member_view_rules::{
    both_names_are_valid, member_observation_source, named_members_are_live,
    observed_name_is_valid, observed_owner_counts, page_is_full,
};
use cma_types::SubjectId;
use mongodb::{bson::DateTime, options::Hint};
use std::collections::{BTreeMap, BTreeSet};

const QUERY_BUDGET: Duration = Duration::from_secs(1);
const MAX_MEMBER_NAME: usize = 128;
const MAX_SANDBOX_NAME: usize = 256;
const MAX_OWNER_NAME: usize = 512;

/// The observation cannot be shown. It names no cause to its reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unobserved;

/// The live members in the order of their expiry, and whether more exist.
#[derive(Debug)]
pub struct ObservedMembers {
    pub members: Vec<Member>,
    pub truncated: bool,
}

// formal: core — Use the exact configured Store before making the bounded Mongo member read. | agent_ownership::member_view_rules::member_observation_source
pub async fn observe_member_page<S: OwnershipSession>(
    ownership: Option<&MongoAgentOwnership<S>>,
    limit: usize,
) -> Result<ObservedMembers, Unobserved> {
    let ownership = member_observation_source(ownership).map_err(unobserved)?;
    ownership.observed_members(limit).await
}

// formal: core — Use the exact configured Store before checking the two supplied members. | agent_ownership::member_view_rules::member_observation_source
pub async fn check_member_pair<S: OwnershipSession>(
    ownership: Option<&MongoAgentOwnership<S>>,
    sender: &str,
    recipient: &str,
) -> Result<(), Unobserved> {
    let ownership = member_observation_source(ownership).map_err(unobserved)?;
    ownership.require_live_members(sender, recipient).await
}

// formal: no decision — Hide the cause of a failed read.
fn unobserved<E>(_: E) -> Unobserved {
    Unobserved
}

// formal: core — Accept a bounded name without control characters. | agent_ownership::member_view_rules::observed_name_is_valid
fn is_valid_name(name: &str, max: usize) -> bool {
    observed_name_is_valid(name.len(), max, name.chars().any(char::is_control))
}

impl<S: OwnershipSession> MongoAgentOwnership<S> {
    // formal: core — Read the live members up to the limit and report whether more exist. | MongoDB driver | The query asks for one row more than the limit. | agent_ownership::member_view_rules::page_is_full
    pub async fn observed_members(&self, limit: usize) -> Result<ObservedMembers, Unobserved> {
        let now = self.server_now().await.map_err(unobserved)?;
        let mut cursor = self
            .members
            .find(doc! {"expires_at": {"$gt": DateTime::from_millis(now)}})
            .projection(member_projection())
            .hint(Hint::Name("agent_manager_members_expiry".into()))
            .sort(doc! {"expires_at": 1})
            .limit((limit + 1) as i64)
            .batch_size((limit + 1) as u32)
            .max_time(QUERY_BUDGET)
            .await
            .map_err(unobserved)?;
        let mut members = Vec::new();
        while let Some(row) = cursor.try_next().await.map_err(unobserved)? {
            if page_is_full(members.len(), limit) {
                return Ok(ObservedMembers {
                    members,
                    truncated: true,
                });
            }
            members.push(records::member_from(&row, S::require_version).map_err(unobserved)?);
        }
        Ok(ObservedMembers {
            members,
            truncated: false,
        })
    }

    // formal: core — Require one live, readable row for each named member. | MongoDB driver | The query filters by protocol, drain flag and server time. Also decided by agent_ownership::member_view_rules::both_names_are_valid. | agent_ownership::member_view_rules::named_members_are_live
    pub async fn require_live_members(
        &self,
        sender: &str,
        recipient: &str,
    ) -> Result<(), Unobserved> {
        let sender_named = is_valid_name(sender, MAX_MEMBER_NAME);
        let recipient_named = is_valid_name(recipient, MAX_MEMBER_NAME);
        if !both_names_are_valid(sender_named, recipient_named) {
            return Err(Unobserved);
        }
        let names: BTreeSet<_> = [sender, recipient].into_iter().collect();
        let named = names.len();
        let rows: Vec<Document> = self
            .members
            .find(doc! {
                "_id": {"$in": names.into_iter().collect::<Vec<_>>()},
                "protocol": i64::from(PROTOCOL_VERSION), "draining": false,
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            })
            .projection(member_projection())
            .limit(3)
            .batch_size(3)
            .max_time(QUERY_BUDGET)
            .await
            .map_err(unobserved)?
            .try_collect()
            .await
            .map_err(unobserved)?;
        let readable = rows
            .iter()
            .filter(|row| records::member_from(row, S::require_version).is_ok())
            .count();
        if named_members_are_live(rows.len(), readable, named) {
            Ok(())
        } else {
            Err(Unobserved)
        }
    }
}

/// The current owner of every requested Sandbox that still exists. The caller
/// names the schema check of its Sandbox rows, which differs from member rows.
// formal: core — Read the owner of each requested Sandbox and refuse a foreign, repeated or unreadable row. | MongoDB driver | The projection bounds each text before it leaves the server. | agent_ownership::member_view_rules::observed_owner_counts
pub async fn observed_owners(
    sandboxes: &Collection<Document>,
    ids: &[SandboxId],
    limit: usize,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<BTreeMap<SandboxId, SubjectId>, Unobserved> {
    let mut owners = BTreeMap::new();
    if ids.is_empty() {
        return Ok(owners);
    }
    let valid = ids
        .iter()
        .filter(|id| is_valid_name(id.as_str(), MAX_SANDBOX_NAME));
    if ids.len() > limit || valid.count() != ids.len() {
        return Err(Unobserved);
    }
    let wanted: BTreeSet<_> = ids.iter().map(SandboxId::as_str).collect();
    let mut cursor = sandboxes
        .find(doc! {"_id": {"$in": wanted.iter().copied().collect::<Vec<_>>()}})
        .projection(doc! {
            "_id": bounded_string("$_id", 257),
            "owner": bounded_string("$owner", 513),
            "document_schema_version": integer("$document_schema_version"),
        })
        .limit((wanted.len() + 1) as i64)
        .batch_size(64)
        .max_time(QUERY_BUDGET)
        .await
        .map_err(unobserved)?;
    while let Some(row) = cursor.try_next().await.map_err(unobserved)? {
        require_version(&row).map_err(unobserved)?;
        let id = row.get_str("_id").map_err(unobserved)?;
        let owner = row.get_str("owner").map_err(unobserved)?;
        let sandbox = SandboxId(id.into());
        let repeated = owners.contains_key(&sandbox);
        let named = is_valid_name(owner, MAX_OWNER_NAME);
        if !observed_owner_counts(wanted.contains(id), repeated, named) {
            return Err(Unobserved);
        }
        owners.insert(sandbox, SubjectId(owner.into()));
    }
    Ok(owners)
}

// formal: no decision — Project one member row with bounded texts and typed numbers.
fn member_projection() -> Document {
    doc! {
        "_id": bounded_string("$_id", 129),
        "document_schema_version": integer("$document_schema_version"),
        "protocol": integer("$protocol"),
        "relay_address": bounded_string("$relay_address", 2049),
        "draining": {"$cond": [{"$eq": [{"$type": "$draining"}, "bool"]}, "$draining", null]},
        "owned_agents": integer("$owned_agents"),
        "max_owned_agents": integer("$max_owned_agents"),
        "expires_at": {"$cond": [{"$eq": [{"$type": "$expires_at"}, "date"]}, "$expires_at", null]},
    }
}

// formal: no decision — Project an integer. Another type becomes -1, which no record accepts.
fn integer(path: &str) -> Document {
    doc! {"$cond": [{"$in": [{"$type": path}, ["int", "long"]]}, {"$toLong": path}, -1_i64]}
}

// formal: no decision — Project a text up to its limit. Another type becomes null.
fn bounded_string(path: &str, max: i32) -> Document {
    doc! {"$cond": [{"$eq": [{"$type": path}, "string"]}, {"$substrCP": [path, 0, max]}, null]}
}
