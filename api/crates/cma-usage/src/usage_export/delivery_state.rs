//! Retained allocated delivery records, claim coordinates and completion data.
use super::{
    allocated_payload::billing_id,
    completeness_rules::retained_text_matches,
    delivery_rules::{
        claim_generation, claim_status, delivery_update, retained_delivery_valid, DeliveryDecision,
        DeliveryStatus,
    },
    EvidenceError, FrozenUsageEvent, Receipt,
};
use cma_types::operation_keys::DeterministicKeyTree;
use mongodb::bson::{self, doc, Bson, DateTime, Document};
use serde::{Deserialize, Serialize};

mod cursor_v1;
pub use super::delivery_rules::claim_predecessor;
use cursor_v1::StoredCursorV1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    version: u8,
    destination: String,
    pub attempt_id: String,
    pub generation: i64,
    lease_until: DateTime,
    due_at: DateTime,
    pub status: Status,
    reason: Option<String>,
    pub receipt: Option<Receipt>,
    cursor: Option<StoredCursorV1>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Accepted,
    Held,
    ProducerForbidden,
}

impl Status {
    // formal: no decision — Project wire and rule variants with the same meaning.
    fn rule(self) -> DeliveryStatus {
        match self {
            Self::Pending => DeliveryStatus::Pending,
            Self::Accepted => DeliveryStatus::Accepted,
            Self::Held => DeliveryStatus::Held,
            Self::ProducerForbidden => DeliveryStatus::ProducerForbidden,
        }
    }
}

// formal: no decision — Project wire and rule variants with the same meaning.
fn wire_status(status: DeliveryStatus) -> Status {
    match status {
        DeliveryStatus::Pending => Status::Pending,
        DeliveryStatus::Accepted => Status::Accepted,
        DeliveryStatus::Held => Status::Held,
        DeliveryStatus::ProducerForbidden => Status::ProducerForbidden,
    }
}

#[derive(Clone, Debug)]
pub struct DeliveryAttempt {
    pub event: FrozenUsageEvent,
    pub destination: String,
    pub attempt_id: String,
    pub generation: i64,
    pub audit: bool,
    pub retained_receipt: Option<Receipt>,
}

pub enum DeliveryOutcome {
    Accepted(Receipt),
    Retry { seconds: u64, reason: &'static str },
    Hold(&'static str),
    ProducerForbidden,
}

// formal: blocked — BSON deserialization supplies the delivery fields and UUID parsing supplies the version. retained_delivery_valid proves the state guard and Receipt::validate binds its receipt.
pub fn state(row: &Document) -> Result<Option<State>, EvidenceError> {
    let Some(value) = row.get("delivery") else {
        return Ok(None);
    };
    let state: State =
        bson::deserialize_from_bson(value.clone()).map_err(|_| EvidenceError::Corrupt)?;
    if !retained_delivery_valid(
        state.version,
        state.generation,
        state.status.rule(),
        state.receipt.is_some(),
        uuid::Uuid::parse_str(&state.attempt_id).is_ok_and(|id| id.get_version_num() == 4),
        state.destination.len(),
    ) {
        return Err(EvidenceError::Corrupt);
    }
    if let Some(receipt) = &state.receipt {
        receipt
            .validate(&FrozenUsageEvent::read(row)?)
            .map_err(|_| EvidenceError::Corrupt)?;
    }
    Ok(Some(state))
}

// formal: blocked — DeterministicKeyTree and DateTime implement the attempt identity and wire time. retained_text_matches, claim_status and claim_generation prove the claim decisions.
pub fn plan_claim(
    event: &FrozenUsageEvent,
    destination: &str,
    audit: bool,
    previous: Option<State>,
) -> Result<Option<State>, EvidenceError> {
    if previous
        .as_ref()
        .is_some_and(|previous| !retained_text_matches(Some(&previous.destination), destination))
        || !claim_status(audit, previous.as_ref().map(|state| state.status.rule()))
    {
        return Ok(None);
    }
    let generation = claim_generation(previous.as_ref().map(|state| state.generation))?;
    let claim = DeterministicKeyTree::new(&event.stream_id, &event.event_id, generation as u64);
    let attempt_id = billing_id(&claim, "delivery-claim", destination);
    let (receipt, cursor) = previous
        .map(|state| (state.receipt, state.cursor))
        .unwrap_or_default();
    Ok(Some(State {
        version: 1,
        destination: destination.into(),
        attempt_id,
        generation,
        lease_until: DateTime::from_millis(0),
        due_at: DateTime::from_millis(0),
        status: Status::Pending,
        reason: None,
        receipt,
        cursor,
    }))
}

pub struct Completion {
    pub status: Status,
    pub update: Vec<Document>,
}

// formal: blocked — BSON Serde and the document macro encode the update. delivery_update proves the outcome, receipt flags, exact reasons and delays.
pub fn plan_completion(
    attempt: &DeliveryAttempt,
    outcome: DeliveryOutcome,
) -> Result<Completion, EvidenceError> {
    let (decision, receipt) = match outcome {
        DeliveryOutcome::Accepted(receipt) => {
            let validated = receipt.validate(&attempt.event).is_ok();
            let same_receipt = attempt.retained_receipt.as_ref().map(|old| old == &receipt);
            (
                DeliveryDecision::Accepted {
                    validated,
                    same_receipt,
                },
                Some(receipt),
            )
        }
        DeliveryOutcome::Retry { seconds, reason } => {
            (DeliveryDecision::Retry { seconds, reason }, None)
        }
        DeliveryOutcome::Hold(reason) => (DeliveryDecision::Held(reason), None),
        DeliveryOutcome::ProducerForbidden => (DeliveryDecision::ProducerForbidden, None),
    };
    let plan = delivery_update(decision)?;
    let status = wire_status(plan.status);
    let status_bson = bson::serialize_to_bson(&status).map_err(|_| EvidenceError::Corrupt)?;
    let reason = bson::serialize_to_bson(&plan.reason).map_err(|_| EvidenceError::Corrupt)?;
    let receipt = if plan.write_receipt {
        let literal = bson::serialize_to_bson(&receipt).map_err(|_| EvidenceError::Corrupt)?;
        Bson::Document(doc! {"$literal":literal})
    } else {
        Bson::String("$delivery.receipt".into())
    };
    let update = vec![doc! {"$set":{
        "delivery.status":{"$literal":status_bson},
        "delivery.reason":{"$literal":reason},
        "delivery.receipt":receipt,
        "delivery.lease_until":"$$NOW",
        "delivery.due_at":{"$dateAdd":{"startDate":"$$NOW","unit":"second","amount":plan.delay_seconds as i64}}
    }}];
    Ok(Completion { status, update })
}
