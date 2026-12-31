//! Read-only observation custody; it never grants native or lifecycle effects.
use super::{
    acquisition::ObservationSource,
    custody::{ObservationDestination, ObservationDestinationError},
    unavailable, Lease,
};
use crate::agent_commands::{command_review::command_requires_review, records};
use futures_util::TryStreamExt;
use layer2_core::{
    agent_ownership::{Member, Membership, OwnershipError},
    ids::{AgentId, AgentResponseId},
    resource_access::{ResourceAccessSnapshot, ResourceAccessStoreError},
    sandbox::{
        agent_observation::{
            AgentObservationToken, ObservedCommand, MAX_OBSERVATION_COHORT, MAX_PAGE_BYTES,
        },
        store::SandboxStoreError,
        Agent, AgentReadError,
    },
    SandboxId,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use std::{future::Future, time::Duration};

pub mod cohort;
pub mod routing;
pub mod rules;
use rules::*;

pub type Snapshots =
    Result<Vec<Result<ResourceAccessSnapshot, ResourceAccessStoreError>>, ResourceAccessStoreError>;

/// The membership, the placement and the readers of the process that serves the reads.
pub trait ObservationReader: ObservationSource {
    /// Whether this process still is a confirmed member.
    fn confirmed_member(&self) -> bool;
    /// The member as which this process serves reads.
    fn instance(&self) -> &str;
    fn protocol(&self) -> i64;
    fn owners(&self) -> Collection<Document>;
    fn command_rows(&self) -> &Collection<Document>;

    /// The member that owns the native effects of this Agent.
    fn native_owner(
        &self,
        id: &AgentId,
    ) -> impl Future<Output = Result<Option<String>, OwnershipError>> + Send;

    /// The member that the placement prefers for the Agents of this Sandbox.
    fn preferred_member<'a>(
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError>;

    fn agent(
        &self,
        id: &AgentId,
    ) -> impl Future<Output = Result<Option<Agent>, SandboxStoreError>> + Send;

    fn snapshots(&self, ids: &[AgentId]) -> impl Future<Output = Snapshots> + Send;
}

/// One stored custody with the time of its read and the refresh that claimed it.
struct Retained {
    lease: Lease,
    now: i64,
    round: String,
}

// formal: blocked — Borrow the compared fields of one token. | Rust String borrow | Three texts are borrowed and the epoch is copied. | observation_reads::a_token_is_compared_in_every_field
pub fn token_facts(token: &AgentObservationToken) -> TokenFacts<'_> {
    TokenFacts {
        agent: token.agent_id.as_str(),
        created_at: &token.created_at,
        instance: &token.instance_id,
        epoch: token.epoch,
    }
}

// formal: blocked — Borrow the compared fields of one stored custody. | Rust String borrow | The round is borrowed and both times are copied. | observation_reads::a_refresh_answers_every_token
fn custody_facts(retained: &Retained) -> CustodyFacts<'_> {
    CustodyFacts {
        token: token_facts(&retained.lease.token),
        round: &retained.round,
        expires: retained.lease.expires,
        now: retained.now,
    }
}

// formal: blocked — Name the answer of the retained custody. | Layer 2 read error and observation authority | The verifier does not see these types; the test names every answer. | observation_reads::every_answer_of_a_retained_custody_has_its_name
pub fn route_seen(
    routed: Option<&Result<ObservationDestination, ObservationDestinationError>>,
) -> RouteSeen {
    match routed {
        None => RouteSeen::NoLiveCustody,
        Some(Ok(_)) => RouteSeen::Served,
        Some(Err(ObservationDestinationError::MemberUnavailable)) => RouteSeen::MemberMissing,
        Some(Err(ObservationDestinationError::Dependency(_))) => RouteSeen::Refused,
    }
}

/// Read the commands of these responses, each with the review that it needs.
// formal: core — Read one command for each response, within the limits of a cohort and a page. | MongoDB driver and BSON readers | A response without a command is reported as missing. Also decided by agent_observation_lease::observer::rules::bytes_within, agent_observation_lease::observer::rules::listed_at. | agent_observation_lease::observer::rules::cohort_admitted
pub async fn observed_commands<S: ObservationReader>(
    source: &S,
    ids: &[AgentResponseId],
) -> Result<Vec<Result<ObservedCommand, AgentReadError>>, AgentReadError> {
    if !cohort_admitted(
        source.confirmed_member(),
        ids.len(),
        1,
        MAX_OBSERVATION_COHORT,
    ) {
        return Err(unavailable("invalid command cohort"));
    }
    let wanted: Vec<_> = ids.iter().map(|id| id.as_str()).collect();
    let mut rows = source
        .command_rows()
        .find(doc! {"response_id":{"$in":wanted}})
        .limit(ids.len() as i64 + 1)
        .batch_size(ids.len() as u32 + 1)
        .max_time(Duration::from_secs(2))
        .await
        .map_err(unavailable)?;
    let (mut responses, mut commands) = (Vec::new(), Vec::new());
    let mut bytes = 0;
    while let Some(row) = rows.try_next().await.map_err(unavailable)? {
        let size = row.to_vec().map_err(unavailable)?.len();
        bytes = bytes_within(bytes, size, MAX_PAGE_BYTES)
            .ok_or_else(|| unavailable("command observation byte budget"))?;
        let record = records::read(&row).map_err(unavailable)?;
        let response = record
            .receipt
            .response_id
            .as_ref()
            .ok_or_else(|| unavailable("command response absent"))?
            .to_string();
        let review_required = command_requires_review(&record, &row);
        if listed_at(&responses, &response).is_some() {
            return Err(unavailable("duplicate response command"));
        }
        responses.push(response);
        commands.push(ObservedCommand {
            record,
            review_required,
        });
    }
    let mut answers = Vec::with_capacity(ids.len());
    for id in ids {
        answers.push(match listed_at(&responses, id.as_str()) {
            Some(index) => Ok(commands[index].clone()),
            None => Err(AgentReadError::NotFound),
        });
    }
    Ok(answers)
}
