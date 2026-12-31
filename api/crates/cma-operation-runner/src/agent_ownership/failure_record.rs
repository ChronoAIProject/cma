//! Additive diagnostics outside the predecessor reader's authority projection.
use super::{
    acquisition_ops::owner_write_matched,
    lease_operation::bounded,
    member_admission::{admit_write, store_deadline, MemberAdmission},
    record_rules::{
        receiver_diagnostics_mode, ReceiverDiagnosticsMode, ReceiverDiagnosticsSetting,
    },
    records::token_filter,
    OwnershipError, OwnershipToken,
};
use cma_sandbox_contract::owner_protocol::OwnershipFailure;
use futures_util::FutureExt;
use mongodb::{
    bson::{doc, Bson, Document},
    Collection,
};
use sha2::{Digest, Sha256};

// formal: core — Refuse while diagnostics are off or another writer holds the member, then report whether the exact owner took the one write. | mongodb driver and tokio timeout | The filter names the exact live owner. | agent_ownership::acquisition_ops::owner_write_matched
pub async fn record_failure(
    owners: &Collection<Document>,
    admission: Option<&MemberAdmission>,
    diagnostics_enabled: bool,
    token: &OwnershipToken,
    failure: OwnershipFailure,
) -> Result<(), OwnershipError> {
    if !diagnostics_enabled {
        return Err(unavailable("receiver diagnostics are disabled"));
    }
    let filter = token_filter(token)?;
    let update = failure_update(token, failure)?;
    // Diagnostics share the owner row with fenced renewals. Revocation
    // waits for this attempt, so never queue behind an active writer.
    let _permit = admit_write(
        admission,
        &token.instance_id,
        store_deadline(),
        "receiver_failure",
    )
    .now_or_never()
    .ok_or_else(|| unavailable("owner busy during diagnostic write"))?
    .map_err(unavailable)?;
    bounded(async {
        let result = owners
            .update_one(filter, update)
            .await
            .map_err(unavailable)?;
        if owner_write_matched(result.matched_count) {
            Ok(())
        } else {
            Err(OwnershipError::Stale)
        }
    })
    .await
}

// formal: blocked — Let MongoDB keep the first failure of the exact owner and epoch, and hash the member identity in the record. | failure_record::the_first_failure_of_an_owner_is_kept_by_the_update_itself
pub fn failure_update(
    token: &OwnershipToken,
    failure: OwnershipFailure,
) -> Result<Vec<Document>, OwnershipError> {
    let epoch = i64::try_from(token.epoch).map_err(invalid)?;
    let instance_sha256 = format!("{:x}", Sha256::digest(token.instance_id.as_bytes()));
    // BSON integers cannot represent the entire advertised u64 lease range.
    // Decimal128 retains it exactly, including deliberately incompatible values.
    let lease_ms = failure
        .lease_ms
        .map(|lease| {
            lease
                .to_string()
                .parse()
                .map(Bson::Decimal128)
                .map_err(invalid)
        })
        .transpose()?
        .unwrap_or(Bson::Null);
    let record = doc! {
        "owner_epoch": epoch,
        "owner_instance_sha256": &instance_sha256,
        "owner_protocol": i64::from(token.protocol),
        "phase": failure.phase.as_str(), "reason": failure.reason.as_str(),
        "http_status": failure.http_status.map(i32::from),
        "protocol": failure.protocol.map(i64::from),
        "lease_ms": lease_ms,
    };
    Ok(vec![doc! {"$set": {"receiver_failure": {"$cond": [
        {"$and": [
            {"$eq": ["$receiver_failure.owner_epoch", epoch]},
            {"$eq": ["$receiver_failure.owner_instance_sha256", {"$literal": instance_sha256}]},
            {"$eq": ["$receiver_failure.owner_protocol", i64::from(token.protocol)]},
        ]},
        "$receiver_failure",
        {"$mergeObjects": [{"$literal": record}, {"observed_at": "$$NOW"}]},
    ]}}}])
}

// formal: core — Project the environment read and preserve its existing configuration refusal. | agent_ownership::record_rules::receiver_diagnostics_mode
pub fn diagnostics_enabled(
    value: Result<String, std::env::VarError>,
) -> Result<bool, OwnershipError> {
    let setting = match value.as_deref() {
        Err(std::env::VarError::NotPresent) => ReceiverDiagnosticsSetting::Absent,
        Err(std::env::VarError::NotUnicode(_)) => ReceiverDiagnosticsSetting::NonUnicode,
        Ok(text) => ReceiverDiagnosticsSetting::Text(text),
    };
    match receiver_diagnostics_mode(setting) {
        ReceiverDiagnosticsMode::Disabled => Ok(false),
        ReceiverDiagnosticsMode::Enabled => Ok(true),
        ReceiverDiagnosticsMode::Invalid => Err(invalid(
            "CHRONO_AGENT_MANAGER_OWNERSHIP_DIAGNOSTICS_ENABLED must be true or false",
        )),
    }
}

// formal: no decision — Describe an unavailable write by the original error text.
fn unavailable(error: impl std::fmt::Display) -> OwnershipError {
    OwnershipError::Unavailable(error.to_string())
}

// formal: no decision — Describe an invalid value by the original error text.
fn invalid(error: impl std::fmt::Display) -> OwnershipError {
    OwnershipError::Invalid(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ownership_diagnostics_require_explicit_true_without_relaxing_invalid_configuration() {
        assert_eq!(
            diagnostics_enabled(Err(std::env::VarError::NotPresent)),
            Ok(false)
        );
        assert_eq!(diagnostics_enabled(Ok("false".into())), Ok(false));
        assert_eq!(diagnostics_enabled(Ok("true".into())), Ok(true));
        for invalid in ["", "1", "TRUE", " true", "false "] {
            assert!(diagnostics_enabled(Ok(invalid.into())).is_err());
        }
        assert!(
            diagnostics_enabled(Err(std::env::VarError::NotUnicode("invalid".into()))).is_err()
        );
    }
}
