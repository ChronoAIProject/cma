//! The scan lease fences only scheduling state. It grants no Agent authority.

use std::time::{Duration, Instant};

use futures_util::TryStreamExt;
use layer2_core::AgentId;
use mongodb::{
    bson::{self, doc, DateTime, Document},
    options::{Hint, ReturnDocument},
    Collection,
};
use serde::{de::Error as _, Deserialize, Deserializer};

pub use super::rules::Lane;
use super::{
    rules::{
        lane_page, lane_status, last_page, other_lane, owned_after, owned_step, owned_wraps,
        scan_claim, scan_lease, scan_move, stored_lane, OwnedStep, ScanClaim, PAGE_ROWS,
    },
    ScanError,
};
use cma_kit_mongo::transactions::is_duplicate_key;

pub const QUERY_DEADLINE: Duration = Duration::from_secs(1);
const SCAN_ID: &str = "stale-admitted-turns-v1";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Position {
    #[serde(deserialize_with = "read_lane")]
    pub lane: Lane,
    pub after: Option<String>,
    pub wrapped_at: Option<DateTime>,
}

// formal: core — Read a stored lane only from its exact name. | Serde | Any other name is a decode error. | stale_turns::rules::stored_lane
fn read_lane<'de, D: Deserializer<'de>>(source: D) -> Result<Lane, D::Error> {
    let name = String::deserialize(source)?;
    stored_lane(&name).ok_or_else(|| D::Error::custom("unknown stale-turn lane"))
}

pub struct Lease {
    token: String,
    pub position: Position,
    pub now: DateTime,
}

pub struct Page {
    pub rows: Vec<Document>,
    pub eof: bool,
}

#[derive(Default)]
pub struct OwnedPosition {
    next: Lane,
    in_progress: OwnedLanePosition,
    waiting_action: OwnedLanePosition,
    traversal_started: Option<Instant>,
}

#[derive(Default)]
struct OwnedLanePosition {
    after: Option<(String, i64)>,
    wrapped: bool,
}

impl OwnedPosition {
    // formal: core — Read the two lanes in turn. | standard clock | The first page starts the time of the traversal. | stale_turns::rules::other_lane
    pub fn next_lane(&mut self) -> Lane {
        let lane = self.next;
        self.next = other_lane(lane);
        self.traversal_started.get_or_insert_with(Instant::now);
        lane
    }

    // formal: core — Continue an owned lane after the rows that were examined and record a full traversal. | BSON, standard clock and metrics | A row without its Agent or order is invalid. | stale_turns::rules::owned_step
    pub fn advance(&mut self, lane: Lane, page: &Page, examined: usize) -> Result<(), ScanError> {
        let step = owned_step(page.eof, examined, page.rows.len());
        let position = match lane {
            Lane::InProgress => &mut self.in_progress,
            Lane::WaitingAction => &mut self.waiting_action,
        };
        match step {
            OwnedStep::Restart => position.after = None,
            OwnedStep::After { row } => position.after = Some(owned_row(&page.rows[row])?),
            OwnedStep::Stay => {}
        }
        let wraps = owned_wraps(
            self.in_progress.wrapped,
            self.waiting_action.wrapped,
            lane,
            step,
        );
        self.in_progress.wrapped = wraps.in_progress;
        self.waiting_action.wrapped = wraps.waiting_action;
        if wraps.complete {
            if let Some(started) = self.traversal_started.replace(Instant::now()) {
                metrics::histogram!("cma_stale_turn_full_traversal_seconds", "scope" => "owner")
                    .record(started.elapsed().as_secs_f64());
            }
        }
        Ok(())
    }
}

// formal: blocked — Read the Agent and the command order of one examined row. | BSON | Both integer widths are accepted and any other type is invalid. | stale_turns::an_owned_lane_continues_after_the_last_examined_row
fn owned_row(row: &Document) -> Result<(String, i64), ScanError> {
    let agent = row.get_str("agent_id").map_err(|_| ScanError::Invalid)?;
    let order = row
        .get_i64("agent_order")
        .or_else(|_| row.get_i32("agent_order").map(i64::from))
        .map_err(|_| ScanError::Invalid)?;
    Ok((agent.to_owned(), order))
}

/// Borrow the stores for the scheduling lease and the Agent command queue.
pub struct ScanStore<'a> {
    pub state: &'a Collection<Document>,
    pub agent_commands: &'a Collection<Document>,
    pub document_schema_version: i64,
}

impl ScanStore<'_> {
    // formal: core — Take the scan only after the stored lease has ended on the database clock, and only with our own token. | MongoDB driver, UUID and BSON | A lost insert race is no claim. | stale_turns::rules::scan_claim
    pub async fn claim(&self) -> Result<Option<Lease>, ScanError> {
        let token = uuid::Uuid::new_v4().to_string();
        let lease = scan_lease();
        let expired = doc! {(lease.take): [
            {"$ifNull": ["$scan_expires_at", DateTime::from_millis(0)]}, "$$NOW",
        ]};
        let row = self
            .state
            .find_one_and_update(
                doc! {"_id": {"scan": SCAN_ID}},
                vec![doc! {"$replaceWith": {"$cond": [
                    expired,
                    {"$mergeObjects": ["$$ROOT", {
                    // Replica startup checks every row in the owner collection.
                    "document_schema_version": {"$ifNull": [
                        "$document_schema_version", self.document_schema_version,
                    ]},
                    "scan_token": {"$literal": &token},
                    "scan_started_at": "$$NOW",
                    "scan_expires_at": {"$add": ["$$NOW", lease.milliseconds]},
                    }]},
                    "$$ROOT",
                ]}}],
            )
            .upsert(true)
            .return_document(ReturnDocument::After)
            .max_time(QUERY_DEADLINE)
            .await;
        match row {
            Ok(Some(row)) => {
                match scan_claim(
                    row.get_i64("document_schema_version").ok(),
                    self.document_schema_version,
                    row.get_str("scan_token").ok(),
                    &token,
                ) {
                    ScanClaim::Invalid => return Err(ScanError::Invalid),
                    ScanClaim::Other => return Ok(None),
                    ScanClaim::Held => {}
                }
                let now = row
                    .get_datetime("scan_started_at")
                    .map_err(|_| ScanError::Invalid)?;
                let position =
                    bson::deserialize_from_document(row.clone()).map_err(|_| ScanError::Invalid)?;
                Ok(Some(Lease {
                    token,
                    position,
                    now: *now,
                }))
            }
            Ok(None) => Err(ScanError::Invalid),
            Err(error) if is_duplicate_key(&error) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    // formal: core — Read the next page of one lane in identity order. | MongoDB driver | The named index, the projection and the deadline are fixed. | stale_turns::rules::lane_page
    pub async fn page(&self, lease: &Lease) -> Result<Page, ScanError> {
        let page = lane_page(lease.position.lane, lease.position.after.as_deref());
        let mut filter = doc! {"status": page.status};
        if let Some((operator, after)) = page.after {
            filter.insert("_id", doc! {operator: after});
        }
        let rows: Vec<_> = self
            .agent_commands
            .find(filter)
            .sort(doc! {"_id": 1})
            .hint(Hint::Name("agent_command_work_scan".into()))
            .projection(candidate_projection())
            .limit(page.limit)
            .batch_size(PAGE_ROWS)
            .max_time(QUERY_DEADLINE)
            .await?
            .try_collect()
            .await?;
        Ok(Page {
            eof: last_page(rows.len()),
            rows,
        })
    }

    /// Index the page by the Agent and its command order. The ownership
    /// snapshot limits discovery only. Settlement still checks live authority.
    // formal: core — Read the next page of one lane for the supplied Agents in command order. | MongoDB driver | No Agent means no read. The named index, the projection and the deadline are fixed. | stale_turns::rules::owned_after
    pub async fn owned_page(
        &self,
        agents: &[AgentId],
        position: &OwnedPosition,
        lane: Lane,
    ) -> Result<Page, ScanError> {
        if agents.is_empty() {
            return Ok(Page {
                eof: true,
                rows: Vec::new(),
            });
        }
        let mut filter = doc! {
            "agent_id": {"$in": agents.iter().map(AgentId::as_str).collect::<Vec<_>>()},
            "status": lane_status(lane),
        };
        let after = match lane {
            Lane::InProgress => &position.in_progress.after,
            Lane::WaitingAction => &position.waiting_action.after,
        };
        if let Some((agent, order)) = after {
            let after = owned_after(agent, *order);
            filter.insert(
                "$or",
                vec![
                    doc! {"agent_id": {(after.later_agent.0): after.later_agent.1}},
                    doc! {
                        "agent_id": after.same_agent,
                        "agent_order": {(after.later_order.0): after.later_order.1},
                    },
                ],
            );
        }
        let mut projection = candidate_projection();
        projection.insert("agent_order", 1);
        // Use the same database clock as the shared observation lease.
        projection.insert("scan_now", "$$NOW");
        let rows: Vec<_> = self
            .agent_commands
            .find(filter)
            .sort(doc! {"agent_id": 1, "agent_order": 1})
            .hint(Hint::Name("agent_command_queue".into()))
            .projection(projection)
            .limit(lane_page(lane, None).limit)
            .batch_size(PAGE_ROWS)
            .max_time(QUERY_DEADLINE)
            .await?
            .try_collect()
            .await?;
        Ok(Page {
            eof: last_page(rows.len()),
            rows,
        })
    }

    /// Returning false means another replica may have taken the scan. Progress
    /// from a stale holder must never overwrite the successor's position.
    // formal: core — Store the next position and release the scan only while our own lease still runs. | MongoDB driver and metrics | Exactly one matched row is our own update. | stale_turns::rules::scan_move
    pub async fn advance(
        &self,
        lease: &Lease,
        last_examined: Option<&str>,
        eof: bool,
    ) -> Result<bool, ScanError> {
        let position = &lease.position;
        let next = scan_move(position.lane, eof, last_examined, position.after.as_deref());
        let fields = doc! {
            "lane": lane_status(next.lane),
            "after": {"$literal": next.after},
            "wrapped_at": if next.wrapped { "$$NOW" } else { "$wrapped_at" },
        };
        let result = self
            .state
            .update_one(
                doc! {"_id": {"scan": SCAN_ID}, "scan_token": &lease.token,
                "document_schema_version": self.document_schema_version,
                "$expr": {(scan_lease().keep): ["$scan_expires_at", "$$NOW"]}},
                vec![doc! {"$set": fields}, doc! {"$unset": "scan_token"}],
            )
            .await?;
        if result.matched_count == 1 && next.wrapped {
            if let Some(previous) = position.wrapped_at {
                let elapsed = lease.now.timestamp_millis() - previous.timestamp_millis();
                metrics::histogram!("cma_stale_turn_full_traversal_seconds")
                    .record(elapsed.max(0) as f64 / 1000.0);
            }
        }
        Ok(result.matched_count == 1)
    }
}

// formal: no decision — Name the command fields that a candidate needs.
fn candidate_projection() -> Document {
    doc! {
        "_id": 1, "agent_id": 1, "status": 1, "record.receipt.envelope.command.type": 1,
        "explicit_control.response_command_id": 1, "turn_cancel.turn_sequence": 1,
        "record.work.dispatch.fenced_at": 1, "record.work.dispatch.delivery": 1,
        "record.work.observation.delivery": 1,
        "record.work.dispatch.turn_sequence": 1, "record.work.dispatch.runtime_generation": 1,
    }
}
