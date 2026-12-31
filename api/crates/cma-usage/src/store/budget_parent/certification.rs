use crate::budget::{
    stored_applied::applied_booking,
    stored_booking_day::booking_day_check,
    stored_parent_rules::matches_certification_version,
    stored_receipt::{certified_units, StoredParent, StoredReceipt},
    stored_terminal::{
        conflict_plan, pending_terminal, ConflictPlan, ConservativeBooking, DebitSource,
        StoredDebit,
    },
};
use serde::{Deserialize, Serialize};

use super::TurnRecord;

mod v2;
pub use v2::CertificationV2;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Certification {
    V1(CertificationV1),
    V2(CertificationV2),
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(try_from = "u32", into = "u32")]
struct Version<const EXPECTED: u32>;

impl<const EXPECTED: u32> TryFrom<u32> for Version<EXPECTED> {
    type Error = &'static str;

    // formal: core — Validate the Serde version with the exact constant and map a mismatch to its retained wire error. | budget::stored_parent_rules::matches_certification_version
    fn try_from(version: u32) -> Result<Self, Self::Error> {
        matches_certification_version(EXPECTED, version)
            .then_some(Self)
            .ok_or("unsupported certification version")
    }
}

impl<const EXPECTED: u32> From<Version<EXPECTED>> for u32 {
    // formal: no decision — Encode the one version represented by the type.
    fn from(_: Version<EXPECTED>) -> Self {
        EXPECTED
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CertificationV1 {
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
    owner: cma_types::SubjectId,
    agent_id: cma_types::AgentId,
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
    #[serde(with = "BookingSourceWire")]
    source: DebitSource,
    at: u64,
    owner_day: u64,
    units: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(
    remote = "DebitSource",
    rename = "BookingSource",
    rename_all = "snake_case"
)]
enum BookingSourceWire {
    Certified,
    Conservative,
}

impl Certification {
    // formal: core — Dispatch the Serde wire variant to its retained terminal or enrollment rules. | budget::stored_terminal::pending_terminal
    pub(super) fn valid(&self, record: &TurnRecord) -> bool {
        match self {
            Self::V1(certification) => certification.valid(record),
            Self::V2(certification) => certification.valid(record),
        }
    }
}

impl Receipt {
    // formal: core — Pass the decoded receipt and parent identity and token counts directly to the valuation rule. | budget::stored_receipt::certified_units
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
    // formal: no decision — Copy the decoded debit fields to the rule's input.
    fn stored(&self) -> StoredDebit {
        StoredDebit {
            source: self.source,
            units: self.units,
            at: self.at,
            owner_day: self.owner_day,
        }
    }
}

// formal: core — Use Jiff and time for the accounting day requested by booking_day_check, then apply BookingDayCheck::matches. | budget::stored_booking_day::BookingDayCheck::matches
fn valid_booking(record: &TurnRecord, debit: StoredDebit, expected_units: u64) -> bool {
    let Some(check) = booking_day_check(debit.units, expected_units, debit.at, debit.owner_day)
    else {
        return false;
    };
    let reservation = &record.reservation;
    let attributed_day = reservation.policy.day(check.booked_at).ok();
    check.matches(attributed_day, reservation.last_usage_at)
}

// formal: core — Carry out the owner's calendar check before testing the custody coverage. | budget::stored_terminal::ConservativeBooking::covers_observed
fn check_conservative_booking(record: &TurnRecord, booking: ConservativeBooking) -> bool {
    valid_booking(record, booking.debit, booking.expected_units) && booking.covers_observed()
}

// formal: core — Run the original calendar check when the retained conflict plan requires one. | budget::stored_terminal::conflict_plan
fn conflict(record: &TurnRecord, final_units: u64, debit: Option<&OriginalDebit>) -> bool {
    match conflict_plan(
        &record.reservation,
        final_units,
        debit.map(OriginalDebit::stored),
    ) {
        ConflictPlan::Refuse => false,
        ConflictPlan::AcceptUnbooked => true,
        ConflictPlan::CheckBooking(booking) => check_conservative_booking(record, booking),
    }
}

// formal: core — Resolve the planned accounting day through Jiff and time before comparing the signed correction. | budget::stored_applied::AppliedBooking::matches_correction
fn applied(
    record: &TurnRecord,
    final_units: u64,
    calls: u64,
    debit: &OriginalDebit,
    correction: i64,
) -> bool {
    let Some(plan) = applied_booking(
        &record.reservation,
        final_units,
        calls,
        debit.stored(),
        correction,
    ) else {
        return false;
    };
    valid_booking(record, plan.debit, plan.expected_units) && plan.matches_correction()
}

impl CertificationV1 {
    // formal: core — Decode the V1 receipt and dispatch its declared outcome to the corresponding terminal and booking rules. | budget::stored_receipt::certified_units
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
