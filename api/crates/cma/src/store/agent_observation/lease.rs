use super::*;

pub(super) struct Lease {
    pub token: AgentObservationToken,
    pub expires: i64,
}

pub(super) fn read(row: &Document) -> Result<Lease, AgentReadError> {
    let integer = |field| {
        row.get_i64(field)
            .or_else(|_| row.get_i32(field).map(i64::from))
            .map_err(unavailable)
    };
    if integer("document_schema_version")? != 1 {
        return Err(unavailable("unsupported read custody version"));
    }
    let epoch = u64::try_from(integer("epoch")?).map_err(unavailable)?;
    let id = row.get_str("_id").map_err(unavailable)?;
    let created = row.get_str("created_at").map_err(unavailable)?;
    let instance = row.get_str("instance_id").map_err(unavailable)?;
    let expires = row
        .get_datetime("expires_at")
        .map_err(unavailable)?
        .timestamp_millis();
    let next = row
        .get_datetime("next_refresh_at")
        .map_err(unavailable)?
        .timestamp_millis();
    row.get_str("round").map_err(unavailable)?;
    if (epoch == 0 && (expires != 0 || next != 0))
        || id.is_empty()
        || id.len() > 256
        || instance.is_empty()
        || instance.len() > 256
        || layer2_core::seconds_from_rfc3339(created).is_none()
        || next > expires
    {
        return Err(unavailable("invalid read custody"));
    }
    Ok(Lease {
        token: AgentObservationToken {
            agent_id: AgentId(id.into()),
            created_at: created.into(),
            instance_id: instance.into(),
            epoch,
        },
        expires,
    })
}

pub(super) fn filter(token: &AgentObservationToken) -> Result<Document, AgentReadError> {
    Ok(
        doc! {"_id": token.agent_id.as_str(), "created_at": &token.created_at, "instance_id": &token.instance_id, "epoch": i64::try_from(token.epoch).map_err(unavailable)?, "document_schema_version": 1_i64},
    )
}

pub(super) fn serving_member<'a>(
    instance: &str,
    membership: &'a layer2_core::agent_ownership::Membership,
) -> Option<&'a Member> {
    membership.members.iter().find(|member| {
        member.instance_id == instance && member.is_live(membership.now_ms) && !member.draining
    })
}

// Renew an idle retained lease before it can expire during peer admission (3s)
// or before a newly opened observer's first 1s refresh tick.
const RENEW_MARGIN_MS: i64 = 5_000;

pub(super) fn needs_renewal(
    lease: &Lease,
    membership: &layer2_core::agent_ownership::Membership,
) -> bool {
    lease.expires.saturating_sub(membership.now_ms) < RENEW_MARGIN_MS
        && serving_member(&lease.token.instance_id, membership).is_some()
}

impl MongoAgentObservation {
    // A still-live member would otherwise keep renewing its obsolete read
    // epoch on every reconnect. Preserve the watermark for normal acquisition,
    // which also starts the next refresh at least one second after handoff.
    pub(super) async fn expire_observers(
        &self,
        tokens: &[AgentObservationToken],
        moved: &std::collections::BTreeSet<String>,
    ) -> Result<(), AgentReadError> {
        let filters: Vec<_> = tokens
            .iter()
            .filter(|token| {
                token.instance_id == self.coordinator.instance_id
                    && moved.contains(token.agent_id.as_str())
            })
            .map(filter)
            .collect::<Result<_, _>>()?;
        self.leases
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

    pub(super) async fn extend_retained(
        &self,
        token: &AgentObservationToken,
    ) -> Result<Option<Document>, AgentReadError> {
        let mut query = filter(token)?;
        query.insert("$expr", doc! {"$gt": ["$expires_at", "$$NOW"]});
        self.leases
            .find_one_and_update(
                query,
                vec![doc! {"$set": {
                    "expires_at": {"$max": ["$expires_at", {"$add": ["$$NOW", LEASE_MS]}]},
                }}],
            )
            .return_document(mongodb::options::ReturnDocument::After)
            .await
            .map_err(unavailable)
    }
}

pub(super) fn destination(
    lease: Lease,
    created_at: &str,
    membership: &layer2_core::agent_ownership::Membership,
    started: Instant,
) -> Result<ObservationDestination, ObservationDestinationError> {
    if lease.token.created_at != created_at {
        return Err(unavailable("read custody incarnation changed").into());
    }
    let member = serving_member(&lease.token.instance_id, membership)
        .ok_or(ObservationDestinationError::MemberUnavailable)?;
    let remaining = lease
        .expires
        .min(member.expires_at_ms)
        .saturating_sub(membership.now_ms);
    if remaining <= 0 {
        return Err(unavailable("read custody expired").into());
    }
    let authority = AgentObservationAuthority::new(
        lease.token,
        started + Duration::from_millis(remaining as u64),
    );
    if !authority.current() {
        return Err(unavailable("read custody expired during routing").into());
    }
    Ok(ObservationDestination {
        member: member.clone(),
        authority,
        reselected: false,
    })
}
