use layer2_core::budget::parent_certification::{debit_correction, pending_liability};
use mongodb::bson::Document;
use serde::{Deserialize, Serialize};

use super::TurnRecord;

mod v2;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum Certification {
    V1(CertificationV1),
    V2(v2::CertificationV2),
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(try_from = "u32", into = "u32")]
struct Version<const EXPECTED: u32>;

impl<const EXPECTED: u32> TryFrom<u32> for Version<EXPECTED> {
    type Error = &'static str;

    fn try_from(version: u32) -> Result<Self, Self::Error> {
        (version == EXPECTED)
            .then_some(Self)
            .ok_or("unsupported certification version")
    }
}

impl<const EXPECTED: u32> From<Version<EXPECTED>> for u32 {
    fn from(_: Version<EXPECTED>) -> Self {
        EXPECTED
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CertificationV1 {
    version: Version<1>,
    receipt: Receipt,
    outcome: Outcome,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    producer: String,
    id: String,
    digest: String,
    owner: layer2_core::SubjectId,
    agent_id: layer2_core::AgentId,
    turn_sequence: u64,
    runtime_generation: u64,
    input_tokens: u64,
    output_tokens: u64,
    model_calls: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum Outcome {
    PendingTerminal {},
    RefusedConflict {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        debit: Option<OriginalDebit>,
    },
    Applied {
        debit: OriginalDebit,
        correction: i64,
    },
}

// Owner, timezone, valuation and platform period/shard come from the
// same retained parent record. `at` is the booking time, after any day rollover.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct OriginalDebit {
    source: BookingSource,
    at: u64,
    owner_day: u64,
    units: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum BookingSource {
    Certified,
    Conservative,
}

pub(super) fn present(record: &Document) -> bool {
    record.contains_key("certification")
}

impl Certification {
    pub(super) fn valid(&self, record: &TurnRecord) -> bool {
        match self {
            Self::V1(certification) => certification.valid(record),
            Self::V2(certification) => certification.valid(record),
        }
    }
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && id.trim() == id && !id.chars().any(char::is_control)
}

impl Receipt {
    fn final_units(&self, record: &TurnRecord) -> Option<u64> {
        if !valid_id(&self.producer)
            || !valid_id(&self.id)
            || self.digest.len() != 64
            || !self
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || self.owner != record.owner
            || self.agent_id != record.agent_id
            || Some(self.turn_sequence) != record.turn_sequence
            || self.runtime_generation == 0
            || Some(self.runtime_generation) != record.runtime_generation
        {
            return None;
        }
        record
            .reservation
            .policy
            .value_usage(self.input_tokens, self.output_tokens)
            .ok()
            .filter(|units| *units <= i64::MAX as u64)
    }
}

impl OriginalDebit {
    fn valid(&self, record: &TurnRecord, expected_units: u64) -> bool {
        self.units == expected_units
            && record.reservation.policy.day(self.at) == Ok(self.owner_day)
            && self.at >= record.reservation.last_usage_at
    }

    fn conservative(&self, record: &TurnRecord) -> bool {
        self.source == BookingSource::Conservative
            && self.valid(record, record.reservation.reserved_units)
            && self.units >= record.reservation.observed
    }
}

fn uncertified(record: &TurnRecord) -> bool {
    !record.reservation.final_usage_known && record.reservation.final_model_calls.is_none()
}

fn pending(record: &TurnRecord, final_units: u64) -> bool {
    uncertified(record)
        && !record.reservation.settled
        && pending_liability(&record.reservation, final_units)
            == Ok(record.reservation.reserved_units)
}

fn conflict(record: &TurnRecord, final_units: u64, debit: Option<&OriginalDebit>) -> bool {
    uncertified(record)
        && record.reservation.reserved_units >= final_units
        && record.reservation.observed > final_units
        && record.reservation.settled == debit.is_some()
        && debit.is_none_or(|debit| debit.conservative(record))
}

fn applied(
    record: &TurnRecord,
    final_units: u64,
    calls: u64,
    debit: &OriginalDebit,
    correction: i64,
) -> bool {
    let reservation = &record.reservation;
    let expected_units = match debit.source {
        BookingSource::Certified => final_units,
        BookingSource::Conservative => reservation.reserved_units,
    };
    reservation.settled
        && reservation.final_usage_known
        && reservation.final_model_calls == Some(calls)
        && reservation.observed == final_units
        && (debit.source == BookingSource::Conservative
            || reservation.reserved_units >= final_units)
        && debit.valid(record, expected_units)
        && debit_correction(final_units, debit.units) == Ok(correction)
}

impl CertificationV1 {
    fn valid(&self, record: &TurnRecord) -> bool {
        let Some(final_units) = self.receipt.final_units(record) else {
            return false;
        };
        match &self.outcome {
            Outcome::PendingTerminal {} => pending(record, final_units),
            Outcome::RefusedConflict { debit } => conflict(record, final_units, debit.as_ref()),
            Outcome::Applied { debit, correction } => applied(
                record,
                final_units,
                self.receipt.model_calls,
                debit,
                *correction,
            ),
        }
    }
}
