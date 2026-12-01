//! Reader for the main-execution certification lifecycle.
use serde::{Deserialize, Deserializer, Serialize};

use super::{
    applied, conflict, pending, uncertified, valid_id, OriginalDebit, Receipt, TurnRecord, Version,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::store::budget) struct CertificationV2 {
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

fn present_debit<'de, D>(deserializer: D) -> Result<Option<OriginalDebit>, D::Error>
where
    D: Deserializer<'de>,
{
    // Absence identifies a conflict before settlement. A stored null is malformed.
    OriginalDebit::deserialize(deserializer).map(Some)
}

impl CertificationV2 {
    pub(super) fn valid(&self, record: &TurnRecord) -> bool {
        let reservation = &record.reservation;
        if !valid_id(&self.cohort)
            || record.runtime_generation.unwrap_or_default() == 0
            || record
                .period_shard
                .is_some_and(|shard| shard >= super::super::counters::COUNT)
        {
            return false;
        }
        match &self.outcome {
            Outcome::EnrolledUncertified {} => {
                uncertified(record)
                    && !reservation.settled
                    && reservation.reserved_units >= reservation.observed
            }
            Outcome::SettledAwaitingReceipt { debit } => {
                uncertified(record) && reservation.settled && debit.conservative(record)
            }
            Outcome::PendingTerminal { receipt } => receipt
                .final_units(record)
                .is_some_and(|units| pending(record, units)),
            Outcome::Applied {
                receipt,
                debit,
                correction,
            } => receipt.final_units(record).is_some_and(|units| {
                applied(record, units, receipt.model_calls, debit, *correction)
            }),
            Outcome::RefusedConflict { receipt, debit } => {
                reservation.reserved_units >= reservation.observed
                    && receipt
                        .final_units(record)
                        .is_some_and(|units| conflict(record, units, debit.as_ref()))
            }
        }
    }
}
