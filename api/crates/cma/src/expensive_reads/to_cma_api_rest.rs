//! Definitions that move to `cma-api-rest`.

use super::*;

pub(crate) async fn enforce(
    State(budget): State<Arc<ReadBudget>>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(lane) = lanes::classify(&request) else {
        return next.run(request).await;
    };
    let retain_frames = budget
        .policy
        .as_deref()
        .map_or(budget.retain_frames, |policy| {
            crate::runtime_policy::enabled(
                policy,
                cma_runtime_policy::RuntimeSwitchKey::ReadFrameBudget,
            )
        });
    let deadline = Instant::now() + budget.timeout.min(lane.timeout());
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let preview = (path == Some(lanes::FILE_CONTENT))
        .then(|| lanes::small_file_read(request.uri()))
        .flatten();
    let Some(permit) = budget.acquire(lane, deadline, preview.is_some()).await else {
        return busy(lane);
    };
    let reservation = if matches!(lane, Lane::Conversation | Lane::Metadata) {
        // Refuse a full transport budget before downstream rate limits or I/O.
        let Ok(bytes) = budget
            .conversation_bytes
            .clone()
            .try_acquire_many_owned(MIN_CONVERSATION_CHARGE as u32)
        else {
            return busy(lane);
        };
        Some(bytes)
    } else {
        None
    };
    let metadata = matches!(
        path,
        Some("/api/v1/agents/{id}/artifacts" | "/api/v1/agents/{id}/artifacts/{artifact_id}")
    );
    let byte_limit = if let Some((preview, limit)) = preview {
        request.extensions_mut().insert(preview);
        budget.response_bytes.min(limit)
    } else if metadata {
        budget.response_bytes.min(METADATA_BYTES)
    } else {
        budget.response_bytes
    };
    let byte_limit = byte_limit.min(lane.bytes());
    let Ok(response) = tokio::time::timeout_at(deadline, next.run(request)).await else {
        return private(HttpProblem::RequestBudgetUnavailable.into_response());
    };
    let (mut parts, body) = response.into_parts();
    let (permit, byte_limit) = if let Some(mut bytes) = reservation {
        // Charge before encoding large JSON. Unknown streams reserve the
        // full response and to_bytes enforces the charge even for false hints.
        let limit = if let Some(ConversationBytes(length)) = parts.extensions.remove() {
            if length > byte_limit {
                return private(HttpProblem::RequestBudgetUnavailable.into_response());
            }
            length
        } else {
            body.size_hint()
                .upper()
                .unwrap_or(u64::MAX)
                .min(byte_limit as u64) as usize
        };
        if limit > MIN_CONVERSATION_CHARGE {
            let extra = limit - MIN_CONVERSATION_CHARGE;
            let Ok(added) = budget
                .conversation_bytes
                .clone()
                .try_acquire_many_owned(extra as u32)
            else {
                return busy(lane);
            };
            bytes.merge(added);
        }
        drop(permit);
        (bytes, limit)
    } else if lane == Lane::Report {
        let limit = body
            .size_hint()
            .upper()
            .unwrap_or(u64::MAX)
            .min(byte_limit as u64) as usize;
        let mut permit = permit;
        let extra = limit.div_ceil(MIN_CONVERSATION_CHARGE).saturating_sub(1);
        if extra > 0 {
            let Ok(added) = budget.reports.clone().try_acquire_many_owned(extra as u32) else {
                return busy(lane);
            };
            permit.merge(added);
        }
        (permit, limit)
    } else {
        (permit, byte_limit)
    };
    let Ok(Ok(bytes)) = tokio::time::timeout_at(deadline, to_bytes(body, byte_limit)).await else {
        return private(HttpProblem::RequestBudgetUnavailable.into_response());
    };
    let body = retained::body(bytes, permit, retain_frames);
    Response::from_parts(parts, body)
}
