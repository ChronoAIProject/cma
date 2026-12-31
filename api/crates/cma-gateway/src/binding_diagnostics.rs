//! Bounded validation of retained runtime binding observations.
pub use crate::rules::binding_diagnostic_rules::valid_text;
use crate::rules::binding_diagnostic_rules::{
    diagnostic_holds_allowed, overview_report_evidence, overview_size_allowed,
    peer_headers_allowed, peer_relay_url_allowed, peer_request_allowed, report_capacity,
    reserve_hold_bytes, sample_allowed, timestamps_allowed, HoldObservation, PeerUrlParts,
};
use crate::rules::next_reservation;
use axum::http::{HeaderMap, Method, Uri};
use layer2_core::{
    binding_diagnostics::{
        BindingDiagnosticsError, BindingHoldOverview, BindingHoldReport, BindingHoldSample,
        HoldPhase, MAX_HOLDS_PER_REPORTER,
    },
    seconds_from_rfc3339,
};
use std::collections::BTreeSet;

pub const MAX_REPORT_BYTES: usize = 256 * 1024;

/// Resolve the observation path on an admitted peer relay origin.
// formal: core — Apply the verified origin check and install the supplied observation path. | rules::binding_diagnostic_rules::peer_relay_url_allowed
pub fn peer_relay_url(
    address: &str,
    observation_path: &str,
) -> Result<reqwest::Url, BindingDiagnosticsError> {
    let mut url = reqwest::Url::parse(address).map_err(|_| BindingDiagnosticsError::Unavailable)?;
    if !peer_relay_url_allowed(PeerUrlParts {
        scheme: url.scheme(),
        host: url.host().is_some(),
        username: url.username(),
        password: url.password().is_some(),
        query: url.query().is_some(),
        fragment: url.fragment().is_some(),
        path: url.path(),
    }) {
        return Err(BindingDiagnosticsError::Unavailable);
    }
    url.set_path(observation_path);
    Ok(url)
}

/// Return the single incoming proof header for subsequent request authentication.
// formal: core — Apply readiness, method, query and header count checks before returning the original proof header. | rules::binding_diagnostic_rules::peer_request_allowed
pub fn peer_request_header<'a>(
    ready: bool,
    method: &Method,
    uri: &Uri,
    headers: &'a HeaderMap,
    proof_header: &str,
) -> Result<&'a str, BindingDiagnosticsError> {
    if !peer_request_allowed(
        ready,
        method.as_str(),
        uri.query().is_some(),
        headers.get_all(proof_header).iter().count(),
    ) {
        return Err(BindingDiagnosticsError::Forbidden);
    }
    headers
        .get(proof_header)
        .and_then(|value| value.to_str().ok())
        .ok_or(BindingDiagnosticsError::Forbidden)
}

/// The exact body and proof header of a bounded peer reply, pending authentication.
pub struct PeerObservationResponse {
    pub bytes: Vec<u8>,
    pub signature: String,
}

/// Read one peer reply without decoding or altering its signed bytes.
// formal: core — Apply the exact status and advertised size gate before reading the original signed bytes within the chunk limit. | rules::binding_diagnostic_rules::peer_headers_allowed
pub async fn read_peer_response(
    mut response: reqwest::Response,
    proof_header: &str,
) -> Result<PeerObservationResponse, BindingDiagnosticsError> {
    if !peer_headers_allowed(
        response.status().as_u16(),
        response.headers().get_all(proof_header).iter().count(),
        response.content_length(),
        MAX_REPORT_BYTES as u64,
    ) {
        return Err(BindingDiagnosticsError::Unavailable);
    }
    let signature = response
        .headers()
        .get(proof_header)
        .and_then(|value| value.to_str().ok())
        .ok_or(BindingDiagnosticsError::Unavailable)?
        .to_owned();
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| BindingDiagnosticsError::Unavailable)?
    {
        if next_reservation(bytes.len(), chunk.len(), MAX_REPORT_BYTES).is_none() {
            return Err(BindingDiagnosticsError::Unavailable);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(PeerObservationResponse { bytes, signature })
}

/// Finalize the authorized observations in reporter order before returning the overview.
// formal: core — Sort and bound the retained reports, count distinct Sandbox IDs, and apply the verified overview counts and byte ceiling. | rules::binding_diagnostic_rules::overview_report_evidence
pub fn finish_overview(
    mut reports: Vec<BindingHoldReport>,
    registered_reporters: usize,
    page_truncated: bool,
    now: impl FnOnce() -> String,
) -> Result<BindingHoldOverview, BindingDiagnosticsError> {
    reports.sort_by(|left, right| left.reporter.cmp(&right.reporter));
    bound_reports(&mut reports)?;
    let observed_sandboxes = reports
        .iter()
        .flat_map(|report| &report.sample.holds)
        .map(|hold| &hold.sandbox_id)
        .collect::<BTreeSet<_>>()
        .len();
    let observed_at = now();
    let (unavailable_reporters, truncated) = overview_report_evidence(
        registered_reporters,
        reports.len(),
        page_truncated,
        reports.iter().any(|report| report.sample.truncated),
    );
    let overview = BindingHoldOverview {
        observed_at,
        observed_sandboxes,
        registered_reporters,
        unavailable_reporters,
        truncated,
        reports,
    };
    let encoded_bytes = serde_json::to_vec(&overview)
        .map_err(|_| BindingDiagnosticsError::Unavailable)?
        .len();
    if !overview_size_allowed(encoded_bytes, MAX_REPORT_BYTES) {
        return Err(BindingDiagnosticsError::Unavailable);
    }
    Ok(overview)
}

// formal: core — Apply the exact remaining budget to each measured hold in reporter order and mark reports after the first refusal. | rules::binding_diagnostic_rules::reserve_hold_bytes
pub fn bound_reports(reports: &mut [BindingHoldReport]) -> Result<(), BindingDiagnosticsError> {
    let mut remaining = report_capacity(reports.len(), MAX_REPORT_BYTES);
    for report in reports {
        let mut bounded = Vec::new();
        for hold in std::mem::take(&mut report.sample.holds) {
            let size = serde_json::to_vec(&hold)
                .map_err(|_| BindingDiagnosticsError::Unavailable)?
                .len();
            remaining = reserve_hold_bytes(remaining, size);
            if remaining.is_some() {
                bounded.push(hold);
            } else {
                report.sample.truncated = true;
            }
        }
        report.sample.holds = bounded;
    }
    Ok(())
}

// formal: blocked — Decode the retained timestamp text and read the sample clock. | seconds_from_rfc3339 and the supplied clock | timestamps_allowed, sample_allowed and diagnostic_holds_allowed prove the byte bounds, time and count, and exact hold admission. | binding_diagnostics::diagnostic_sample_checks_age_count_and_exact_phase
pub fn validate_sample(
    sample: &BindingHoldSample,
    clock_ms: impl FnOnce() -> Option<u64>,
) -> Result<(), BindingDiagnosticsError> {
    if !timestamps_allowed(sample.observed_at.as_bytes(), None) {
        return Err(BindingDiagnosticsError::Unavailable);
    }
    let observed =
        seconds_from_rfc3339(&sample.observed_at).ok_or(BindingDiagnosticsError::Unavailable)?;
    let now_ms = clock_ms().ok_or(BindingDiagnosticsError::Unavailable)?;
    if !sample_allowed(observed, now_ms, sample.holds.len(), MAX_HOLDS_PER_REPORTER) {
        return Err(BindingDiagnosticsError::Unavailable);
    }
    let mut observations = Vec::with_capacity(sample.holds.len());
    for hold in &sample.holds {
        if !timestamps_allowed(
            hold.first_held_at.as_bytes(),
            hold.retry_not_before.as_deref().map(str::as_bytes),
        ) {
            return Err(BindingDiagnosticsError::Unavailable);
        }
        let first = seconds_from_rfc3339(&hold.first_held_at)
            .ok_or(BindingDiagnosticsError::Unavailable)?;
        let retry = hold
            .retry_not_before
            .as_ref()
            .map(|value| seconds_from_rfc3339(value).ok_or(BindingDiagnosticsError::Unavailable))
            .transpose()?;
        observations.push(HoldObservation {
            sandbox: hold.sandbox_id.as_str(),
            owner: hold.owner.as_str(),
            attempts: hold.attempts,
            first,
            retry,
            deferred: hold.phase == HoldPhase::Deferred,
        });
    }
    diagnostic_holds_allowed(&observations, observed)
        .then_some(())
        .ok_or(BindingDiagnosticsError::Unavailable)
}
