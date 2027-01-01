use cma_usage::budget::{
    stored_applied::applied_booking_holds,
    stored_booking_day::booking_day_check,
    stored_parent_rules::matches_certification_version,
    stored_receipt::{certified_units, StoredParent, StoredReceipt},
    stored_terminal::{
        conflict_holds, conservative_booking_holds, pending_terminal, ConservativeBooking,
        DebitSource, StoredDebit,
    },
};
use mongodb::bson::Document;
use serde::{Deserialize, Serialize};

use super::TurnRecord;

#[cfg(test)]
mod tests;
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
        matches_certification_version(EXPECTED, version)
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

impl Receipt {
    fn final_units(&self, record: &TurnRecord) -> Option<u64> {
        certified_units(
            StoredReceipt {
                producer: &self.producer,
                id: &self.id,
                digest: &self.digest,
                owner: self.owner.as_str(),
                agent: self.agent_id.as_str(),
                turn_sequence: self.turn_sequence,
                runtime_generation: self.runtime_generation,
                input_tokens: self.input_tokens,
                output_tokens: self.output_tokens,
            },
            StoredParent {
                owner: record.owner.as_str(),
                agent: record.agent_id.as_str(),
                turn_sequence: record.turn_sequence,
                runtime_generation: record.runtime_generation,
                policy: &record.reservation.policy,
            },
        )
    }
}

impl OriginalDebit {
    fn stored(&self) -> StoredDebit {
        StoredDebit {
            source: match self.source {
                BookingSource::Certified => DebitSource::Certified,
                BookingSource::Conservative => DebitSource::Conservative,
            },
            units: self.units,
            at: self.at,
            owner_day: self.owner_day,
        }
    }
}

// formal: blocked — Use Jiff and time for the accounting day requested by booking_day_check, then apply BookingDayCheck::matches. | Jiff time zone rules | Usage proves booking_day_check and BookingDayCheck::matches. The time zone library supplies the accounting day between them. | store::budget::inventory::certification_tests::v2::canonical_reader_rejects_invalid_v2_state_and_identity
fn valid_booking(record: &TurnRecord, debit: StoredDebit, expected_units: u64) -> bool {
    let Some(check) = booking_day_check(debit.units, expected_units, debit.at, debit.owner_day)
    else {
        return false;
    };
    let reservation = &record.reservation;
    let attributed_day = reservation.policy.day(check.booked_at).ok();
    check.matches(attributed_day, reservation.last_usage_at)
}

// formal: blocked — Supply the accounting day when the conservative booking rule asks for it. | Jiff time zone rules | Usage proves conservative_booking_holds. The time zone library supplies the accounting day. | store::budget::certification::tests::stored_certification_keeps_terminal_states
fn check_conservative_booking(record: &TurnRecord, booking: ConservativeBooking) -> bool {
    conservative_booking_holds(&booking, |debit, units| valid_booking(record, debit, units))
}

// formal: blocked — Supply the accounting day when the conflict rule asks for it. | Jiff time zone rules | Usage proves conflict_holds. The time zone library supplies the accounting day. | store::budget::certification::tests::stored_certification_keeps_terminal_states
fn conflict(record: &TurnRecord, final_units: u64, debit: Option<&OriginalDebit>) -> bool {
    conflict_holds(
        &record.reservation,
        final_units,
        debit.map(OriginalDebit::stored),
        |debit, units| valid_booking(record, debit, units),
    )
}

// formal: blocked — Resolve the planned accounting day through Jiff and time before comparing the signed correction. | Jiff time zone rules | Usage proves applied_booking_holds. The time zone library supplies the accounting day when the rule asks for it. | store::budget::inventory::certification_tests::v2::canonical_reader_preserves_each_v2_state
fn applied(
    record: &TurnRecord,
    final_units: u64,
    calls: u64,
    debit: &OriginalDebit,
    correction: i64,
) -> bool {
    applied_booking_holds(
        &record.reservation,
        final_units,
        calls,
        debit.stored(),
        correction,
        |debit, units| valid_booking(record, debit, units),
    )
}

impl CertificationV1 {
    fn valid(&self, record: &TurnRecord) -> bool {
        let Some(final_units) = self.receipt.final_units(record) else {
            return false;
        };
        match &self.outcome {
            Outcome::PendingTerminal {} => pending_terminal(&record.reservation, final_units),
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
