use super::{
    payload::{self, Ids},
    records::{Captured, Stream},
    records_v2::Version,
    *,
};
use layer2_core::{sandbox::SandboxStatus, sandbox_usage_evidence::MinuteFact};
use serde_json::Value;

// Agree the allocated correction wire format with NyxID before adding a
// writer. NyxID currently expects usage facts with evidence revision 2 or later.

fn version_header(
    event: &mut Value,
    capture: &Captured,
    version: Version,
) -> Result<(), SandboxStoreError> {
    if let Version::V2(_) = version {
        event["schema_version"] = 2.into();
        event["algorithm_version"] = "lifecycle-minute-split-v2".into();
        event["source_digest"] = version.digest(capture)?.into();
    }
    Ok(())
}

pub(super) fn opening(
    stream: &Stream,
    capture: &Captured,
    id: &str,
    now: u64,
    version: Version,
) -> Result<Value, SandboxStoreError> {
    let mut event = payload::opening(stream, capture, id, now)?;
    version_header(&mut event, capture, version)?;
    Ok(event)
}

pub(super) fn usage(
    stream: &Stream,
    capture: &Captured,
    facts: &[MinuteFact],
    ids: &Ids,
    part: u64,
    now: u64,
    version: Version,
) -> Result<Value, SandboxStoreError> {
    let mut event = payload::usage(stream, capture, facts, ids, part, now)?;
    if let Version::V2(prior) = version {
        let prior = prior.ok_or_else(corrupt)?;
        let values = event["facts"].as_array_mut().ok_or_else(corrupt)?;
        for value in values {
            add_lifecycle(value, prior)?;
        }
    }
    version_header(&mut event, capture, version)?;
    Ok(event)
}

pub(super) fn add_lifecycle(
    value: &mut Value,
    prior: SandboxStatus,
) -> Result<(), SandboxStoreError> {
    let millis = |field: &str| -> Result<u64, SandboxStoreError> {
        value[field]
            .as_str()
            .ok_or_else(corrupt)?
            .parse()
            .map_err(|_| corrupt())
    };
    let duration = millis("end_ms")?
        .checked_sub(millis("start_ms")?)
        .ok_or_else(corrupt)?;
    let paused = if prior == SandboxStatus::Paused {
        if value["audit_time"]["compute_uptime_ms"] != "0" {
            return Err(corrupt());
        }
        duration
    } else {
        0
    };
    value["lifecycle_state"] = prior.as_str().into();
    value["audit_time"]["paused_ms"] = paused.to_string().into();
    Ok(())
}
