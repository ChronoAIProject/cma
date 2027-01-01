//! Bind an admitted retry to the new work fence in the claim transaction.
use super::rules::{claim_plan, claim_reads_park, probe_due, ClaimMarker, ClaimPlan, ParkPair};
use super::*;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::DateTime;

/// What a claim may do with the park it observed.
pub enum ClaimPark {
    Proceed,
    Hold,
    Retry(Document),
}

/// A settled claim, or one that first needs the server time in the caller's session.
pub enum ClaimStep<'a> {
    Settled(ClaimPark),
    Probe(ClaimProbe<'a>),
}

/// A scheduled probe that this claim may consume.
pub struct ClaimProbe<'a> {
    agent: &'a AgentId,
    marker: &'a Document,
    successor: &'a ActiveOpLease,
    at_ms: i64,
}

impl ClaimProbe<'_> {
    /// Consume the probe if the server time has reached it. `None` means that the row is gone.
    // formal: core — Consume a scheduled probe only when it is due. | BSON | Compare both stored times in milliseconds. | agent_inspection_park::rules::probe_due
    pub fn settle(&self, now: Option<DateTime>) -> Result<ClaimPark, SandboxStoreError> {
        if !probe_due(self.at_ms, now.map(DateTime::timestamp_millis)) {
            return Ok(ClaimPark::Hold);
        }
        consumed(self.agent, self.marker, self.successor).map(ClaimPark::Retry)
    }
}

// formal: core — Hold, release or consume the park of the claimed operation. | BSON and Agent types | Observe the stored fields, decode the incumbent lease and compare both bindings. | agent_inspection_park::rules::claim_plan
pub fn for_claim<'a>(
    enabled: bool,
    row: &'a Document,
    current: &'a Agent,
    parent: &Sandbox,
    successor: &'a ActiveOpLease,
) -> Result<ClaimStep<'a>, SandboxStoreError> {
    let marker = row.get_document(FIELD).ok();
    let operation = marker.map_or(ParkText::Absent, |marker| text(marker, "operation"));
    let envelope = row.contains_key("op_lease");
    let (true, Some(marker)) = (
        claim_reads_park(enabled, marker.is_some(), envelope, operation),
        marker,
    ) else {
        return Ok(ClaimStep::Settled(ClaimPark::Proceed));
    };
    let incumbent = row_lease(row)?;
    let binding = marker.get_document("binding").ok().and_then(|binding| {
        mongodb::bson::deserialize_from_document::<RuntimeBinding>(binding.clone()).ok()
    });
    let observed = ClaimMarker {
        version: marker.get_i64("version").ok(),
        inspection_confirmed: marker.get_bool("inspection_confirmed").ok(),
        id_present: marker.get_str("id").is_ok(),
        operation: marker.get_str("operation").ok(),
        fence: marker.get_i64("fence").ok(),
        originating_fence: marker.get_i64("originating_fence").ok(),
        retry: marker.get_bool("retry").ok(),
        probe_at_ms: marker
            .get_datetime("probe_at")
            .ok()
            .map(|at| at.timestamp_millis()),
    };
    let binding = ParkPair {
        stored: binding.as_ref(),
        current: parent.runtime.as_ref(),
    };
    let same = |stored: &RuntimeBinding, current: &RuntimeBinding| stored == current;
    Ok(
        match claim_plan(&observed, &binding, same, &incumbent, successor) {
            ClaimPlan::Proceed => ClaimStep::Settled(ClaimPark::Proceed),
            ClaimPlan::Hold => ClaimStep::Settled(ClaimPark::Hold),
            ClaimPlan::Retry => {
                ClaimStep::Settled(ClaimPark::Retry(consumed(&current.id, marker, successor)?))
            }
            ClaimPlan::Probe { at_ms } => ClaimStep::Probe(ClaimProbe {
                agent: &current.id,
                marker,
                successor,
                at_ms,
            }),
        },
    )
}

/// Read the time of the server beside the Agent, on the caller's session. None means that the row is gone.
pub type ReadServerTime<S> =
    for<'a> fn(
        &'a S,
        &'a AgentId,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<DateTime>, SandboxStoreError>>;

/// One claim, with the Agent row that its transaction read.
pub struct ParkedClaim<'a> {
    pub row: &'a Document,
    pub current: &'a Agent,
    pub parent: &'a Sandbox,
    pub successor: &'a ActiveOpLease,
}

/// Bind an admitted retry to the new work fence in the claim transaction.
// formal: blocked — Read the server time only for a scheduled probe, and settle the probe with it. | MongoDB driver and borrowed BSON | Decided by agent_inspection_park::rules::claim_plan, agent_inspection_park::rules::probe_due. Every other claim is settled without a read. | inspection_parking::only_a_scheduled_probe_reads_the_server_time
pub async fn claim_in_session<S: Sync>(
    enabled: bool,
    claim: &ParkedClaim<'_>,
    (store, server_time): (&S, ReadServerTime<S>),
    session: &mut ClientSession,
) -> Result<ClaimPark, SandboxStoreError> {
    let current = claim.current;
    match for_claim(enabled, claim.row, current, claim.parent, claim.successor)? {
        ClaimStep::Settled(claim) => Ok(claim),
        ClaimStep::Probe(probe) => {
            let now = server_time(store, &current.id, session).await?;
            probe.settle(now)
        }
    }
}

// formal: core — Write the consumed retry with its next observation and the successor fence. | BSON | Number the next observation, then replace the fixed fields of the stored park. | agent_inspection_park::rules::next_generation
fn consumed(
    agent: &AgentId,
    marker: &Document,
    successor: &ActiveOpLease,
) -> Result<Document, SandboxStoreError> {
    let mut consumed = marker.clone();
    consumed.remove("probe_at");
    consumed.remove("retry");
    consumed.insert("probe_spent", true);
    consumed.insert("retry_claimed", true);
    let generation = next_observation_generation(Some(marker))?;
    consumed.insert("id", observation_id(agent, successor, generation)?);
    consumed.insert("generation", generation);
    consumed.insert(
        "fence",
        signed(successor.op_fence, "inspection retry operation fence")
            .map_err(SandboxStoreError::Corrupt)?,
    );
    Ok(consumed)
}
