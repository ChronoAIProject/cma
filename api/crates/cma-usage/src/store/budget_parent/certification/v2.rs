//! Reader for the main-execution certification lifecycle.
use serde::{Deserialize, Deserializer, Serialize};

use crate::budget::stored_terminal::{
    pending_terminal, require_present_debit, v2_awaiting_booking, v2_conflict_holds, v2_enrolled,
    v2_parent,
};

use super::{
    applied, check_conservative_booking, valid_booking, OriginalDebit, Receipt, TurnRecord, Version,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CertificationV2 {
    version: Version<2>,
    cohort: String,
    scope: Scope,
    outcome: Outcome,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Scope {
    MainExecution,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum Outcome {
    EnrolledUncertified {},
    SettledAwaitingReceipt {
        debit: OriginalDebit,
    },
    PendingTerminal {
        receipt: Receipt,
    },
    Applied {
        receipt: Receipt,
        debit: OriginalDebit,
        correction: i64,
    },
    RefusedConflict {
        receipt: Receipt,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present_debit"
        )]
        debit: Option<OriginalDebit>,
    },
}

// formal: core — The Serde deserializer decodes a present debit field and supplies its exact result. | budget::stored_terminal::require_present_debit
fn present_debit<'de, D>(deserializer: D) -> Result<Option<OriginalDebit>, D::Error>
where
    D: Deserializer<'de>,
{
    // Absence identifies a conflict before settlement. A stored null is malformed.
    require_present_debit(OriginalDebit::deserialize(deserializer))
}

impl CertificationV2 {
    // formal: core — Check the exact V2 BSON scope and pass its decoded terminal-state inputs to the retained rules. | budget::stored_terminal::v2_parent
    pub(super) fn valid(&self, record: &TurnRecord) -> bool {
        let reservation = &record.reservation;
        if !v2_parent(&self.cohort, record.runtime_generation, record.period_shard) {
            return false;
        }
        match &self.outcome {
            Outcome::EnrolledUncertified {} => v2_enrolled(reservation),
            Outcome::SettledAwaitingReceipt { debit } => {
                v2_awaiting_booking(reservation, debit.stored())
                    .is_some_and(|booking| check_conservative_booking(record, booking))
            }
            Outcome::PendingTerminal { receipt } => receipt
                .final_units(record)
                .is_some_and(|units| pending_terminal(reservation, units)),
            Outcome::Applied {
                receipt,
                debit,
                correction,
            } => receipt.final_units(record).is_some_and(|units| {
                applied(record, units, receipt.model_calls, debit, *correction)
            }),
            Outcome::RefusedConflict { receipt, debit } => v2_conflict_holds(
                reservation,
                || receipt.final_units(record),
                debit.as_ref().map(OriginalDebit::stored),
                |debit, units| valid_booking(record, debit, units),
            ),
        }
    }
}
