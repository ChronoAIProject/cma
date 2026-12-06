//! Credential delivery only after the caller durably adopts a native pool member.
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Status as KubeStatus;
use kube::{api::AttachParams, ResourceExt};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use super::{api_error, rejected, unavailable, AgentSandboxClient, PodBinding};
use crate::{
    runtime_bootstrap::{RuntimeBootstrapReceipt, RuntimeBootstrapRequest},
    Result, RuntimeHandle,
};

pub(super) use crate::runtime_bootstrap::NATIVE_ASSIGNMENT_DEADLINE as ASSIGN_TIMEOUT;
const RECEIPT_LIMIT: usize = 1024;
const STDERR_LIMIT: usize = 4096;
const REFUSAL_DETAIL_LIMIT: usize = 512;
const SAFE_ASSIGNMENT_ENV_KEYS: &[&str] = &[
    "CHRONO_SANDBOX_ID",
    "CHRONO_RUNTIME_GENERATION",
    "CHRONO_RUNTIME_HOME_IDENTITY",
];

impl AgentSandboxClient {
    /// The caller must validate/adopt the claim, immutable template and PVC first.
    /// This delivery step cannot create or transfer resource ownership. Its exact
    /// request is safe to retry after a lost exec response, while this Pod lives.
    pub async fn assign_runtime(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        request: &RuntimeBootstrapRequest,
    ) -> Result<RuntimeBootstrapReceipt> {
        self.validate_assignment(runtime, expected, request)?;
        tokio::time::timeout(ASSIGN_TIMEOUT, async {
            let before = self.assignment_identity(runtime, expected, request).await?;
            let receipt = self.deliver_assignment(&expected.pod_name, request).await?;
            let after = self.assignment_identity(runtime, expected, request).await?;
            // Status/resourceVersion updates are normal; spec/authority changes
            // during delivery cannot turn its receipt into valid provisioning.
            if before.annotations() != after.annotations()
                || before.data["spec"] != after.data["spec"]
            {
                return Err(rejected("Sandbox changed during runtime assignment"));
            }
            Ok(receipt)
        })
        .await
        .map_err(|_| unavailable("runtime assignment timed out"))?
    }

    pub(crate) async fn confirm_staging_startup_failure(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        mut bootstrap: RuntimeBootstrapRequest,
        receipt: &RuntimeBootstrapReceipt,
    ) -> Result<()> {
        receipt.validate_for(&bootstrap)?;
        self.validate_assignment(runtime, expected, &bootstrap)?;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            if self.pod_binding(runtime).await? != *expected {
                return Err(rejected(
                    "runtime incarnation changed before staging confirmation",
                ));
            }
            bootstrap.staging_startup_confirmed = true;
            self.deliver_assignment(&expected.pod_name, &bootstrap)
                .await?;
            Ok(())
        })
        .await
        .map_err(|_| unavailable("staging startup confirmation timed out"))?
    }

    pub(super) fn validate_assignment(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        request: &RuntimeBootstrapRequest,
    ) -> Result<()> {
        request.validate()?;
        let (name, uid) = super::parse_handle(runtime)?;
        if expected.sandbox_name != name
            || expected.sandbox_uid != uid
            || expected.pod_uid != request.pod_uid
            || request.environment.get("CHRONO_RUNTIME_CONTROL_TOKEN")
                != Some(&self.control_token(name))
        {
            return Err(rejected("runtime assignment authority mismatch"));
        }
        Ok(())
    }

    async fn assignment_identity(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        request: &RuntimeBootstrapRequest,
    ) -> Result<kube::api::DynamicObject> {
        let (name, _) = super::parse_handle(runtime)?;
        let parameters = kube::api::ListParams::default()
            .labels(&super::pods::selector(name))
            .limit(3);
        let (object, page) = tokio::join!(self.get(runtime), self.pods.list(&parameters));
        let object =
            object?.ok_or_else(|| unavailable("Sandbox disappeared during runtime assignment"))?;
        if let Some(encoded) = object.annotations().get(super::NATIVE_HOME_ANNOTATION) {
            let origin: super::NativePoolHomeOrigin = serde_json::from_str(encoded)
                .map_err(|_| rejected("invalid native runtime origin"))?;
            origin.validate_for(
                &self.config.namespace,
                &self.config.deployment,
                &origin.claim.request.home,
            )?;
            self.pools.observe_claim(&origin.claim).await?;
            self.pools.member_owned(&object, &origin.claim)?;
            if object.uid().as_deref() != Some(&origin.sandbox_uid) {
                return Err(rejected("native Sandbox changed during runtime assignment"));
            }
        }
        for (annotation, environment) in [
            ("cma/sandbox", "CHRONO_SANDBOX_ID"),
            ("cma/runtime-generation", "CHRONO_RUNTIME_GENERATION"),
            ("cma/home-identity", "CHRONO_RUNTIME_HOME_IDENTITY"),
        ] {
            if object.annotations().get(annotation) != request.environment.get(environment) {
                return Err(rejected(
                    "runtime assignment differs from Sandbox authority",
                ));
            }
        }
        let page = if object.name_any() == name {
            page
        } else {
            self.pods
                .list(
                    &kube::api::ListParams::default()
                        .labels(&super::pods::selector(&object.name_any()))
                        .limit(3),
                )
                .await
        }
        .map_err(api_error)?;
        if self.pod_binding_from_page(&object, page)? != *expected {
            return Err(rejected("Sandbox Pod changed during runtime assignment"));
        }
        Ok(object)
    }

    pub(super) async fn deliver_assignment(
        &self,
        pod_name: &str,
        request: &RuntimeBootstrapRequest,
    ) -> Result<RuntimeBootstrapReceipt> {
        let parameters = AttachParams::default()
            .container("runtime")
            .stdin(true)
            .stdout(true)
            .stderr(true)
            .tty(false);
        // Fixed executable/arguments: no shell, request, token or environment
        // values in exec query parameters, Kubernetes objects or audit records.
        let mut process = self
            .pods
            .exec(
                pod_name,
                ["/usr/local/bin/layer4-runtime", "--assign-runtime"],
                &parameters,
            )
            .await
            .map_err(api_error)?;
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
        let bytes =
            serde_json::to_vec(request).map_err(|_| rejected("invalid runtime assignment"))?;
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
            Ok::<Result<()>, OutputReadError>(result)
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
        if exit_status.as_ref().and_then(|s| s.status.as_deref()) != Some("Success") {
            let exit_code = exit_code_from_status(exit_status.as_ref());
            let raw_detail = if stderr.is_empty() && !stdout.is_empty() {
                stdout.as_slice()
            } else {
                stderr.as_slice()
            };
            let sanitized = sanitize_assignment_output(raw_detail, request);
            let status = exit_status
                .as_ref()
                .and_then(|s| s.status.as_deref())
                .unwrap_or("missing");
            let reason = exit_status
                .as_ref()
                .and_then(|s| s.reason.as_deref())
                .unwrap_or("");
            let typed_refusal =
                permanent_assignment_refusal(exit_status.as_ref(), exit_code, &stderr);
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
        receipt.validate_for(request)?;
        Ok(receipt)
    }
}

fn exit_code_from_status(status: Option<&KubeStatus>) -> Option<i32> {
    status?
        .details
        .as_ref()?
        .causes
        .as_ref()?
        .iter()
        .filter(|cause| cause.reason.as_deref() == Some("ExitCode"))
        .find_map(|cause| cause.message.as_deref()?.trim().parse::<i32>().ok())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypedAssignmentRefusal {
    InvalidContract,
    ExplicitRefusal,
    RefusedClass,
}

impl TypedAssignmentRefusal {
    fn as_str(self) -> &'static str {
        match self {
            Self::InvalidContract => "invalid_contract",
            Self::ExplicitRefusal => "explicit_refusal",
            Self::RefusedClass => "refused_class",
        }
    }
}

fn parse_typed_assignment_refusal(stderr: &[u8]) -> Option<TypedAssignmentRefusal> {
    if stderr.is_empty() || stderr.len() > STDERR_LIMIT {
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

fn parse_typed_assignment_refusal_json(candidate: &str) -> Option<TypedAssignmentRefusal> {
    let value: serde_json::Value = serde_json::from_str(candidate).ok()?;
    let object = value.as_object()?;
    object
        .get("error")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|error| !error.is_empty())?;
    if object.get("refusal").and_then(serde_json::Value::as_bool) == Some(false) {
        return None;
    }
    if object.get("contract").and_then(serde_json::Value::as_str) == Some("invalid") {
        return Some(TypedAssignmentRefusal::InvalidContract);
    }
    if object.get("refusal").and_then(serde_json::Value::as_bool) == Some(true) {
        return Some(TypedAssignmentRefusal::ExplicitRefusal);
    }
    if object.get("class").and_then(serde_json::Value::as_str) == Some("refused") {
        return Some(TypedAssignmentRefusal::RefusedClass);
    }
    None
}

fn permanent_assignment_refusal(
    status: Option<&KubeStatus>,
    exit_code: Option<i32>,
    stderr: &[u8],
) -> Option<(i32, TypedAssignmentRefusal)> {
    let status = status?;
    if status.status.as_deref() != Some("Failure")
        || status.reason.as_deref() != Some("NonZeroExitCode")
    {
        return None;
    }
    let code = exit_code.filter(|code| (1..=127).contains(code))?;
    let refusal = parse_typed_assignment_refusal(stderr)?;
    Some((code, refusal))
}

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

fn sanitize_assignment_output(raw: &[u8], request: &RuntimeBootstrapRequest) -> String {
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
        .filter(|(key, value)| {
            !SAFE_ASSIGNMENT_ENV_KEYS.contains(&key.as_str()) && value.len() >= 6
        })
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
    if trimmed.len() <= REFUSAL_DETAIL_LIMIT {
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
    if bytes.len() > limit {
        return Err(OutputReadError::ExceededBound {
            stream,
            limit,
            sample: bytes,
        });
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "assignment_tests.rs"]
mod tests;
