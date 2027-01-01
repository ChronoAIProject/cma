//! Native Runtime assignment transport and correlated receipt admission.
use std::{future::Future, time::Duration};

use cma_runtime_wire::{
    runtime_bootstrap::{RuntimeBootstrapReceipt, RuntimeBootstrapRequest},
    runtime_failure::WireValueError,
};
use k8s_openapi::{api::core::v1::Pod, apimachinery::pkg::apis::meta::v1::Status as KubeStatus};
use kube::{
    api::{AttachParams, DynamicObject},
    Api, ResourceExt,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use super::{
    assignment_policy::{
        assignment_annotations_match, assignment_candidate_name_matches, assignment_detail,
        assignment_output_fits, assignment_receipt_keeps_authority, assignment_refusal_exit,
        assignment_refusal_kind, assignment_secret, assignment_success, is_exit_code_cause,
        refusal_input_allowed,
    },
    model_pod_binding::PodBinding,
    runtime_recovery::same_retained_binding,
};

pub use super::assignment_policy::{TypedAssignmentRefusal, STDERR_LIMIT};

pub const RECEIPT_LIMIT: usize = 1024;
pub const REFUSAL_DETAIL_LIMIT: usize = 512;
pub const ASSIGN_TIMEOUT: Duration =
    cma_runtime_wire::runtime_bootstrap::NATIVE_ASSIGNMENT_DEADLINE;

#[derive(Debug)]
pub enum AssignmentError {
    Provider(kube::Error),
    Rejected(String),
    Unavailable(&'static str),
    Wire(WireValueError),
}

// formal: no decision — Construct the original owned assignment refusal.
fn rejected(detail: &str) -> AssignmentError {
    AssignmentError::Rejected(detail.into())
}

// formal: no decision — Carry the fixed temporary failure message.
fn unavailable(detail: &'static str) -> AssignmentError {
    AssignmentError::Unavailable(detail)
}

// formal: blocked — Deliver the original request between two reads of the same native authority. | Tokio timeout, typed Pod binding and Kubernetes member snapshots | Preserve the original read, exec, read and spec comparison order. | assignment::tests::exec_refuses_failed_missing_oversized_or_mismatched_receipts_and_identity_races
pub async fn assign_runtime<E: From<AssignmentError>, Read, Deliver>(
    mut identity: impl FnMut() -> Read,
    deliver: Deliver,
) -> Result<RuntimeBootstrapReceipt, E>
where
    Read: Future<Output = Result<DynamicObject, E>>,
    Deliver: Future<Output = Result<RuntimeBootstrapReceipt, E>>,
{
    tokio::time::timeout(ASSIGN_TIMEOUT, async {
        let before = identity().await?;
        let receipt = deliver.await?;
        let after = identity().await?;
        if !assignment_receipt_keeps_authority(
            before.annotations() == after.annotations(),
            before.data["spec"] == after.data["spec"],
        ) {
            return Err(rejected("Sandbox changed during runtime assignment").into());
        }
        Ok(receipt)
    })
    .await
    .map_err(|_| unavailable("runtime assignment timed out"))?
}

// formal: blocked — Deliver staging confirmation to the same qualified incarnation. | Tokio timeout and typed binding | Read and compare the full binding before setting the confirmation flag and sending. | assignment::tests::exec_refuses_failed_missing_oversized_or_mismatched_receipts_and_identity_races
pub async fn confirm_staging_startup_failure<E: From<AssignmentError>, Deliver>(
    expected: &PodBinding,
    mut bootstrap: RuntimeBootstrapRequest,
    binding: impl Future<Output = Result<PodBinding, E>>,
    deliver: impl FnOnce(RuntimeBootstrapRequest) -> Deliver,
) -> Result<(), E>
where
    Deliver: Future<Output = Result<RuntimeBootstrapReceipt, E>>,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        if !same_retained_binding(&binding.await?, expected) {
            return Err(rejected("runtime incarnation changed before staging confirmation").into());
        }
        bootstrap.staging_startup_confirmed = true;
        deliver(bootstrap).await?;
        Ok(())
    })
    .await
    .map_err(|_| unavailable("staging startup confirmation timed out"))?
}

// formal: blocked — Read the original Sandbox and candidate Pod and qualify the bootstrap identity. | Concurrent Kubernetes reads and Layer 3 typed origin | Preserve missing member, origin and annotations, fallback Pod read, and binding error order. | assignment::tests::exec_refuses_failed_missing_oversized_or_mismatched_receipts_and_identity_races
pub async fn assignment_identity<E: From<AssignmentError>>(
    pods: &Api<Pod>,
    name: &str,
    expected: &PodBinding,
    request: &RuntimeBootstrapRequest,
    member: impl Future<Output = Result<Option<DynamicObject>, E>>,
    verify_origin: impl AsyncFnOnce(&DynamicObject) -> Result<(), E>,
    qualify_pod: impl FnOnce(&DynamicObject, Option<Pod>) -> Result<PodBinding, E>,
) -> Result<DynamicObject, E> {
    let (object, pod) = tokio::join!(member, pods.get_opt(name));
    let object =
        object?.ok_or_else(|| unavailable("Sandbox disappeared during runtime assignment"))?;
    verify_origin(&object).await?;
    let annotations = object.annotations();
    let environment = &request.environment;
    if !assignment_annotations_match(
        (
            annotations.get("cma/sandbox").map(String::as_str),
            annotations
                .get("cma/runtime-generation")
                .map(String::as_str),
            annotations.get("cma/home-identity").map(String::as_str),
        ),
        (
            environment.get("CHRONO_SANDBOX_ID").map(String::as_str),
            environment
                .get("CHRONO_RUNTIME_GENERATION")
                .map(String::as_str),
            environment
                .get("CHRONO_RUNTIME_HOME_IDENTITY")
                .map(String::as_str),
        ),
    ) {
        return Err(rejected("runtime assignment differs from Sandbox authority").into());
    }
    let member_name = object.name_any();
    let pod = if assignment_candidate_name_matches(&member_name, name) {
        pod
    } else {
        pods.get_opt(&member_name).await
    }
    .map_err(AssignmentError::Provider)?;
    if !same_retained_binding(&qualify_pod(&object, pod)?, expected) {
        return Err(rejected("Sandbox Pod changed during runtime assignment").into());
    }
    Ok(object)
}

// formal: blocked — Send only the existing assignment request on the fixed provider exec and check the correlated receipt. | Kubernetes AttachedProcess, concurrent Tokio I/O, and Runtime Wire receipt decoder | Preserve stream failure, refusal, send, join and receipt order. | assignment::tests::exec_maps_success_with_empty_or_undecodable_stdout_to_unavailable_and_succeeds_on_retry
pub async fn deliver_assignment(
    pods: &Api<Pod>,
    pod_name: &str,
    request: &RuntimeBootstrapRequest,
) -> Result<RuntimeBootstrapReceipt, AssignmentError> {
    let parameters = AttachParams::default()
        .container("runtime")
        .stdin(true)
        .stdout(true)
        .stderr(true)
        .tty(false);
    // Fixed executable/arguments: no shell, request, token or environment
    // values in exec query parameters, Kubernetes objects or audit records.
    let mut process = pods
        .exec(
            pod_name,
            ["/usr/local/bin/layer4-runtime", "--assign-runtime"],
            &parameters,
        )
        .await
        .map_err(AssignmentError::Provider)?;
    let mut stdin = process
        .stdin()
        .ok_or_else(|| unavailable("runtime assignment stdin missing"))?;
    let stdout = process
        .stdout()
        .ok_or_else(|| unavailable("runtime assignment stdout missing"))?;
    let stderr = process
        .stderr()
        .ok_or_else(|| unavailable("runtime assignment stderr missing"))?;
    let status = process
        .take_status()
        .ok_or_else(|| unavailable("runtime assignment status missing"))?;
    let bytes = serde_json::to_vec(request).map_err(|_| rejected("invalid runtime assignment"))?;
    let sandbox_id = request
        .environment
        .get("CHRONO_SANDBOX_ID")
        .map(String::as_str)
        .unwrap_or("");
    let send = async {
        let result = async {
            stdin
                .write_all(&bytes)
                .await
                .map_err(|_| unavailable("runtime assignment write failed"))?;
            stdin
                .shutdown()
                .await
                .map_err(|_| unavailable("runtime assignment EOF failed"))?;
            Ok(())
        }
        .await;
        drop(stdin);
        Ok::<Result<(), AssignmentError>, OutputReadError>(result)
    };
    let exit = async { Ok::<_, OutputReadError>(status.await) };
    let (sent, stdout, stderr, exit_status) = match tokio::try_join!(
        send,
        bounded_output(stdout, RECEIPT_LIMIT, "stdout"),
        bounded_output(stderr, STDERR_LIMIT, "stderr"),
        exit
    ) {
        Ok(outputs) => outputs,
        Err(OutputReadError::Failed(stream)) => {
            tracing::warn!(
                pod_name = %pod_name,
                pod_uid = %request.pod_uid,
                sandbox_id = %sandbox_id,
                stream = %stream,
                typed_refusal = "none",
                "runtime assignment output stream failed"
            );
            return Err(unavailable("runtime assignment output failed"));
        }
        Err(OutputReadError::ExceededBound {
            stream,
            limit,
            sample,
        }) => {
            let sanitized = sanitize_assignment_output(&sample, request);
            tracing::warn!(
                pod_name = %pod_name,
                pod_uid = %request.pod_uid,
                sandbox_id = %sandbox_id,
                stream = %stream,
                limit,
                typed_refusal = "none",
                output = %sanitized,
                "runtime assignment output exceeded bound"
            );
            return Err(unavailable("runtime assignment output exceeds its bound"));
        }
    };
    if !assignment_success(exit_status.as_ref().and_then(|s| s.status.as_deref())) {
        let exit_code = exit_code_from_status(exit_status.as_ref());
        let raw_detail = assignment_detail(&stdout, &stderr);
        let sanitized = sanitize_assignment_output(raw_detail, request);
        let status = exit_status
            .as_ref()
            .and_then(|s| s.status.as_deref())
            .unwrap_or("missing");
        let reason = exit_status
            .as_ref()
            .and_then(|s| s.reason.as_deref())
            .unwrap_or("");
        let typed_refusal = permanent_assignment_refusal(exit_status.as_ref(), exit_code, &stderr);
        tracing::warn!(
            pod_name = %pod_name,
            pod_uid = %request.pod_uid,
            sandbox_id = %sandbox_id,
            status,
            reason,
            exit_code = ?exit_code,
            typed_refusal = typed_refusal.map_or("none", |(_, refusal)| refusal.as_str()),
            stderr = %sanitized,
            "runtime assignment command failed"
        );
        if let Some((code, _)) = typed_refusal {
            return Err(rejected(&format!(
                "runtime assignment refused by pod={pod_name} pod_uid={} exit_code={code} detail={sanitized}",
                request.pod_uid
            )));
        }
        return Err(unavailable("runtime assignment command did not succeed"));
    }
    sent?;
    process
        .join()
        .await
        .map_err(|_| unavailable("runtime assignment stream failed"))?;
    let Ok(receipt) = serde_json::from_slice::<RuntimeBootstrapReceipt>(&stdout) else {
        let sanitized = sanitize_assignment_output(&stdout, request);
        tracing::warn!(
            pod_name = %pod_name,
            pod_uid = %request.pod_uid,
            sandbox_id = %sandbox_id,
            stdout_len = stdout.len(),
            typed_refusal = "none",
            stdout = %sanitized,
            "runtime assignment receipt could not be decoded"
        );
        return Err(unavailable("runtime assignment receipt is invalid"));
    };
    receipt
        .validate_for(request)
        .map_err(AssignmentError::Wire)?;
    Ok(receipt)
}

// formal: blocked — Read the first parseable ExitCode from the original status causes. | Kubernetes Status and numeric decoding | Filter the exact reason, trim and skip invalid numeric text. | assignment::tests::exec_maps_permanent_nonzero_refusal_to_rejected_and_emits_structured_warn
fn exit_code_from_status(status: Option<&KubeStatus>) -> Option<i32> {
    status?
        .details
        .as_ref()?
        .causes
        .as_ref()?
        .iter()
        .filter(|cause| is_exit_code_cause(cause.reason.as_deref()))
        .find_map(|cause| cause.message.as_deref()?.trim().parse::<i32>().ok())
}

impl TypedAssignmentRefusal {
    // formal: no decision — One literal log label per refusal variant.
    fn as_str(self) -> &'static str {
        match self {
            Self::InvalidContract => "invalid_contract",
            Self::ExplicitRefusal => "explicit_refusal",
            Self::RefusedClass => "refused_class",
        }
    }
}

// formal: blocked — Decode the entire stderr first, then try standalone JSON lines in order. | UTF-8, line splitting and Serde JSON | Restrict parsing to bounded stderr and preserve the earliest valid refusal. | assignment::tests::parse_typed_assignment_refusal_accepts_only_positive_bounded_refusals
pub fn parse_typed_assignment_refusal(stderr: &[u8]) -> Option<TypedAssignmentRefusal> {
    if !refusal_input_allowed(stderr.len()) {
        return None;
    }
    let text = std::str::from_utf8(stderr).ok()?;
    let trimmed = text.trim();
    if let Some(refusal) = parse_typed_assignment_refusal_json(trimmed) {
        return Some(refusal);
    }
    text.lines()
        .map(str::trim)
        .filter(|line| line.starts_with('{') && line.ends_with('}'))
        .find_map(parse_typed_assignment_refusal_json)
}

// formal: blocked — Extract typed refusal evidence from a JSON object. | Serde JSON and trimmed text | Require a nonblank error before applying the proved refusal order. | assignment::tests::parse_typed_assignment_refusal_accepts_only_positive_bounded_refusals
fn parse_typed_assignment_refusal_json(candidate: &str) -> Option<TypedAssignmentRefusal> {
    let value: serde_json::Value = serde_json::from_str(candidate).ok()?;
    let object = value.as_object()?;
    assignment_refusal_kind(
        object
            .get("error")
            .and_then(serde_json::Value::as_str)
            .map(str::trim),
        object.get("refusal").and_then(serde_json::Value::as_bool),
        object.get("contract").and_then(serde_json::Value::as_str),
        object.get("class").and_then(serde_json::Value::as_str),
    )
}

// formal: blocked — Gate the exact stderr on the original Kubernetes status and exit code. | Kubernetes Status and bounded JSON parsing | Preserve the admitted status, reason and inclusive exit range. | assignment::tests::exec_maps_permanent_nonzero_refusal_to_rejected_and_emits_structured_warn
fn permanent_assignment_refusal(
    status: Option<&KubeStatus>,
    exit_code: Option<i32>,
    stderr: &[u8],
) -> Option<(i32, TypedAssignmentRefusal)> {
    let code = assignment_refusal_exit(
        status.and_then(|status| status.status.as_deref()),
        status.and_then(|status| status.reason.as_deref()),
        exit_code,
    )?;
    let refusal = parse_typed_assignment_refusal(stderr)?;
    Some((code, refusal))
}

// formal: blocked — Reproduce the JSON-escaped spelling only when it adds a distinct search pattern. | Serde JSON string encoder | Preserve interior bytes and refuse empty or unchanged output. | assignment::tests::exec_redacts_control_token_and_custom_secret_env_values_on_refusal
fn json_escaped_interior(value: &str) -> Option<String> {
    serde_json::to_string(value)
        .ok()
        .and_then(|encoded| {
            encoded
                .strip_prefix('"')?
                .strip_suffix('"')
                .map(str::to_owned)
        })
        .filter(|escaped| !escaped.is_empty() && escaped != value)
}

// formal: blocked — Apply the original secret scrubbing to bounded diagnostic text. | UTF-8, Serde JSON string escaping and string replacement | A control token echo redacts the entire sample, other private values are removed longest first, and truncation preserves character boundaries. | assignment::tests::exec_redacts_control_token_and_custom_secret_env_values_on_refusal
pub fn sanitize_assignment_output(raw: &[u8], request: &RuntimeBootstrapRequest) -> String {
    let mut text = String::from_utf8_lossy(raw).into_owned();
    if let Some(token) = request
        .environment
        .get("CHRONO_RUNTIME_CONTROL_TOKEN")
        .filter(|token| !token.is_empty())
    {
        if text.contains(token.as_str())
            || json_escaped_interior(token).is_some_and(|escaped| text.contains(escaped.as_str()))
        {
            return "<redacted>".to_owned();
        }
    }
    let mut secrets: Vec<&str> = request
        .environment
        .iter()
        .filter(|(key, value)| assignment_secret(key, value.len()))
        .map(|(_, value)| value.as_str())
        .collect();
    secrets.sort_by(|left, right| right.len().cmp(&left.len()));
    for secret in secrets {
        if let Some(escaped) = json_escaped_interior(secret) {
            text = text.replace(&escaped, "[REDACTED]");
        }
        text = text.replace(secret, "[REDACTED]");
    }
    let mut collapsed = String::with_capacity(text.len());
    let mut previous_was_space = false;
    for ch in text.chars() {
        if ch.is_ascii_control() {
            if !previous_was_space {
                collapsed.push(' ');
                previous_was_space = true;
            }
        } else {
            collapsed.push(ch);
            previous_was_space = ch == ' ';
        }
    }
    let trimmed = collapsed.trim();
    if assignment_output_fits(trimmed.len(), REFUSAL_DETAIL_LIMIT) {
        return trimmed.to_owned();
    }
    let mut end = REFUSAL_DETAIL_LIMIT.saturating_sub(3).min(trimmed.len());
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    let mut truncated = trimmed[..end].to_owned();
    truncated.push_str("...");
    truncated
}

enum OutputReadError {
    Failed(&'static str),
    ExceededBound {
        stream: &'static str,
        limit: usize,
        sample: Vec<u8>,
    },
}

// formal: blocked — Sample up to the first byte beyond the original stream bound. | Tokio AsyncRead | Keep the complete bounded sample and distinguish a stream failure from exceeding the bound. | assignment::tests::exec_maps_oversized_stderr_to_unavailable_with_warn_and_succeeds_on_retry
async fn bounded_output(
    reader: impl AsyncRead + Unpin,
    limit: usize,
    stream: &'static str,
) -> std::result::Result<Vec<u8>, OutputReadError> {
    let mut bytes = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| OutputReadError::Failed(stream))?;
    if !assignment_output_fits(bytes.len(), limit) {
        return Err(OutputReadError::ExceededBound {
            stream,
            limit,
            sample: bytes,
        });
    }
    Ok(bytes)
}
