//! Select, renew and end the stored read custody of one Agent.
use super::custody_rules::{
    extension_live, lease_destination, moved_observer, renewal_due, serving_index, LeaseFacts,
    LeaseRefusal,
};
use super::{
    observer::{rules::same_token, token_facts},
    read, unavailable, Lease,
};
use layer2_core::{
    agent_ownership::{Member, Membership},
    sandbox::{agent_observation::*, AgentReadError},
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

pub const LEASE_MS: i64 = 15_000;

pub struct ObservationDestination {
    pub member: Member,
    pub authority: Arc<AgentObservationAuthority>,
    pub reselected: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ObservationDestinationError {
    #[error("observation member unavailable")]
    MemberUnavailable,
    #[error(transparent)]
    Dependency(#[from] AgentReadError),
}

// formal: blocked — Name the exact lease row of one token. | MongoDB query and standard integer conversion | Every field is copied into the query; an epoch that the store cannot hold is refused. | agent_observation_custody::a_token_names_only_its_own_row
pub fn filter(token: &AgentObservationToken) -> Result<Document, AgentReadError> {
    Ok(
        doc! {"_id": token.agent_id.as_str(), "created_at": &token.created_at, "instance_id": &token.instance_id, "epoch": i64::try_from(token.epoch).map_err(unavailable)?, "document_schema_version": 1_i64},
    )
}

// formal: core — Borrow the first member that serves reads. | Rust slice | Read the selected position. | agent_observation_lease::custody_rules::serving_index
pub fn serving_member<'a>(instance: &str, membership: &'a Membership) -> Option<&'a Member> {
    serving_index(instance, membership).map(|index| &membership.members[index])
}

// formal: blocked — Borrow the compared fields of one lease. | Rust String borrow | Both texts are borrowed and the end is copied unchanged. | agent_observation_custody::a_lease_is_renewed_only_near_its_end
pub(super) fn facts(lease: &Lease) -> LeaseFacts<'_> {
    LeaseFacts {
        created_at: &lease.token.created_at,
        instance_id: &lease.token.instance_id,
        expires: lease.expires,
    }
}

// formal: core — Renew an idle retained lease before it can end. | Layer 2 observation token | Borrow the stored lease. | agent_observation_lease::custody_rules::renewal_due
pub fn needs_renewal(lease: &Lease, membership: &Membership) -> bool {
    renewal_due(&facts(lease), membership)
}

// A still-live member would otherwise keep renewing its obsolete read
// epoch on every reconnect. Preserve the watermark for normal acquisition,
// which also starts the next refresh at least one second after handoff.
// formal: core — End the observer's own leases of the moved Agents. | MongoDB driver | Look up each Agent in the moved set, then end the selected live rows in one update. | agent_observation_lease::custody_rules::moved_observer
pub async fn expire_observers(
    leases: &Collection<Document>,
    own: &str,
    tokens: &[AgentObservationToken],
    moved: &std::collections::BTreeSet<String>,
) -> Result<(), AgentReadError> {
    let mut filters = Vec::new();
    for token in tokens {
        if moved_observer(
            &token.instance_id,
            own,
            moved.contains(token.agent_id.as_str()),
        ) {
            filters.push(filter(token)?);
        }
    }
    leases
        .update_many(
            doc! {"$or": filters, "$expr": {"$gt": ["$expires_at", "$$NOW"]}},
            vec![doc! {"$set": {
                "expires_at": "$$NOW",
                "next_refresh_at": {"$min": ["$next_refresh_at", "$$NOW"]},
            }}],
        )
        .await
        .map_err(unavailable)?;
    Ok(())
}

// formal: core — Extend only the exact live token and verify the returned token. | MongoDB driver and server clock | Keep the newer of its existing expiry and the new server-time limit. Also decided by agent_observation_lease::observer::rules::same_token. | agent_observation_lease::custody_rules::extension_live
pub async fn extend_retained(
    leases: &Collection<Document>,
    token: &AgentObservationToken,
) -> Result<Option<Document>, AgentReadError> {
    let mut query = filter(token)?;
    query.insert("$expr", doc! {"$gt": ["$expires_at", "$$NOW"]});
    let mut extended = leases
        .find_one_and_update(
            query,
            vec![doc! {"$set": {
                "expires_at": {"$max": ["$expires_at", {"$add": ["$$NOW", LEASE_MS]}]},
            }}],
        )
        .return_document(mongodb::options::ReturnDocument::After)
        .projection(doc! {
            "_id": 1, "document_schema_version": 1, "created_at": 1, "instance_id": 1,
            "epoch": 1, "expires_at": 1, "next_refresh_at": 1, "round": 1,
            "lease_write_time": "$$NOW",
        })
        .await
        .map_err(unavailable)?;
    if let Some(row) = &mut extended {
        let stored = read(row)?;
        if !same_token(token_facts(&stored.token), token_facts(token)) {
            return Err(unavailable("extended custody changed its token"));
        }
        let now = row
            .get_datetime("lease_write_time")
            .map_err(unavailable)?
            .timestamp_millis();
        if !extension_live(stored.expires, now, LEASE_MS) {
            return Err(unavailable("extended custody ended before its new limit"));
        }
        row.remove("lease_write_time");
    }
    Ok(extended)
}

// formal: core — Route one read to the member that holds its lease. | Layer 2 observation authority and Tokio Instant | Borrow the lease and the membership, then start the authority with the selected remaining time and refuse one that ended meanwhile. | agent_observation_lease::custody_rules::lease_destination
pub fn destination(
    lease: Lease,
    created_at: &str,
    membership: &Membership,
    started: Instant,
) -> Result<ObservationDestination, ObservationDestinationError> {
    let serving =
        lease_destination(&facts(&lease), created_at, membership).map_err(
            |refusal| match refusal {
                LeaseRefusal::Incarnation => unavailable("read custody incarnation changed").into(),
                LeaseRefusal::Member => ObservationDestinationError::MemberUnavailable,
                LeaseRefusal::Expired => unavailable("read custody expired").into(),
            },
        )?;
    let authority = AgentObservationAuthority::new(
        lease.token,
        started + Duration::from_millis(serving.remaining_ms),
    );
    if !authority.current() {
        return Err(unavailable("read custody expired during routing").into());
    }
    Ok(ObservationDestination {
        member: membership.members[serving.member].clone(),
        authority,
        reselected: false,
    })
}
