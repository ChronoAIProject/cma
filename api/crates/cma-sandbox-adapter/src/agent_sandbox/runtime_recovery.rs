//! Bounded provider maintenance transport under the original runtime authority.
use std::{future::Future, time::Duration};

use k8s_openapi::api::core::v1::Pod;
use kube::{api::AttachParams, Api};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use super::{
    model_pod_binding::PodBinding,
    receiver_incarnation_policy::receiver_expected_container,
    runtime_exec_policy::relay_success_status,
    runtime_recovery_policy::{
        recovery_command_allowed, recovery_output_fits,
        recovery_sandbox_matches, retained_pod_binding_matches, RetainedPodBinding,
    },
};

pub use super::runtime_recovery_policy::IO_LIMIT;
pub const RECOVERY_TIMEOUT: Duration = Duration::from_secs(30);

pub struct RecoveryCommand<'a> {
    pub program: &'a str,
    pub args: &'a [String],
    pub input: &'a [u8],
}

#[derive(Debug)]
pub enum RecoveryError {
    Provider(kube::Error),
    Rejected(&'static str),
    Unavailable(&'static str),
}

// formal: blocked — Execute bounded provider maintenance under the exact retained runtime. | Shared Control capacity, Tokio deadline and qualified binding reads | Validate before capacity, hold the permit through final equality, and cover both discovery and transport with one original deadline. | runtime_recovery::tests::recovery_command_uses_exact_argv_private_stdin_and_owned_identity_before_and_after
pub async fn run_owned_recovery<'a, E, Permit, Read>(
    pods: &Api<Pod>,
    command: RecoveryCommand<'_>,
    acquire: impl Future<Output = Result<Permit, E>>,
    mut binding: impl FnMut() -> Read,
    retained_identity: impl FnOnce() -> Result<(&'a str, &'a str), E>,
) -> Result<Vec<u8>, E>
where
    E: From<RecoveryError>,
    Read: Future<Output = Result<PodBinding, E>>,
{
    if !recovery_command_allowed(
        command.program.as_bytes(),
        command.args,
        command.input.len(),
    ) {
        return Err(RecoveryError::Rejected(
            "runtime recovery command command exceeds its contract",
        )
        .into());
    }
    let _permit = acquire.await?;
    tokio::time::timeout(RECOVERY_TIMEOUT, async {
        let before = binding().await?;
        let (name, uid) = retained_identity()?;
        if !recovery_sandbox_matches(&before.sandbox_name, &before.sandbox_uid, name, uid) {
            return Err(RecoveryError::Rejected(
                "runtime recovery command Sandbox identity mismatch",
            )
            .into());
        }
        if receiver_expected_container(
            before.runtime_container_id.as_deref(),
            before.runtime_restart_count,
        ).is_none() {
            return Err(RecoveryError::Rejected(
                "runtime recovery command container identity is missing",
            )
            .into());
        }
        let output = inspect_pod(pods, &before.pod_name, command).await?;
        if !same_retained_binding(&binding().await?, &before) {
            return Err(RecoveryError::Rejected(
                "Sandbox Pod changed during runtime recovery command",
            )
            .into());
        }
        Ok(output)
    })
    .await
    .map_err(|_| RecoveryError::Unavailable("runtime recovery command timed out"))?
}

// formal: core — Compare both full original Pod bindings before releasing a result. | agent_sandbox::runtime_recovery_policy::retained_pod_binding_matches
pub(super) fn same_retained_binding(actual: &PodBinding, expected: &PodBinding) -> bool {
    retained_pod_binding_matches(binding_fields(actual), binding_fields(expected))
}

// formal: blocked — Project every retained binding field and every IP bit. | Standard IP variant and lossless network-order conversion | Keep IPv4 and IPv6 distinct even when their address numbers are equal. | runtime_recovery::tests::retained_binding_projection_preserves_all_fields
fn binding_fields(binding: &PodBinding) -> RetainedPodBinding<'_> {
    let (ipv6, address) = match binding.pod_ip {
        std::net::IpAddr::V4(address) => (false, u32::from(address) as u128),
        std::net::IpAddr::V6(address) => (true, u128::from(address)),
    };
    RetainedPodBinding {
        sandbox_name: &binding.sandbox_name,
        sandbox_uid: &binding.sandbox_uid,
        pod_name: &binding.pod_name,
        pod_uid: &binding.pod_uid,
        ipv6,
        address,
        generation: binding.runtime_generation,
        container: binding.runtime_container_id.as_deref(),
        restarts: binding.runtime_restart_count,
    }
}

// formal: blocked — Inspect only the caller's already qualified runtime Pod. | Kubernetes AttachedProcess and concurrent Tokio I/O | Preserve command argument order, private bounded stdin and stdout, Success acknowledgement, transport join and abort on drop. | runtime_recovery::tests::recovery_command_rejects_exit_output_and_identity_failures_without_private_diagnostics
pub async fn inspect_pod(
    pods: &Api<Pod>,
    pod_name: &str,
    command: RecoveryCommand<'_>,
) -> Result<Vec<u8>, RecoveryError> {
    let mut parameters = AttachParams::default()
        .container("runtime")
        .stdin(true)
        .stdout(true)
        .stderr(false)
        .tty(false);
    parameters.max_stdin_buf_size = Some(IO_LIMIT);
    parameters.max_stdout_buf_size = Some(IO_LIMIT);
    // No shell or interpolation. The provider supplies a fixed maintenance
    // script; sensitive configuration travels only through bounded stdin.
    let mut process = pods
        .exec(
            pod_name,
            std::iter::once(command.program).chain(command.args.iter().map(String::as_str)),
            &parameters,
        )
        .await
        .map_err(RecoveryError::Provider)?;
    // AttachedProcess aborts its transport on drop, including cancellation,
    // timeout and every bounded-I/O or status failure below.
    let mut stdin = process.stdin().ok_or(RecoveryError::Unavailable(
        "runtime recovery command stdin missing",
    ))?;
    let stdout = process.stdout().ok_or(RecoveryError::Unavailable(
        "runtime recovery command stdout missing",
    ))?;
    let status = process.take_status().ok_or(RecoveryError::Unavailable(
        "runtime recovery command status missing",
    ))?;
    let send = async {
        stdin
            .write_all(command.input)
            .await
            .map_err(|_| RecoveryError::Unavailable("runtime recovery command write failed"))?;
        stdin
            .shutdown()
            .await
            .map_err(|_| RecoveryError::Unavailable("runtime recovery command EOF failed"))?;
        drop(stdin);
        Ok(())
    };
    let exit = async {
        if !relay_success_status(
            status
                .await
                .as_ref()
                .and_then(|status| status.status.as_deref()),
        ) {
            return Err(RecoveryError::Unavailable(
                "runtime recovery command command did not succeed",
            ));
        }
        Ok(())
    };
    let ((), output, ()) = tokio::try_join!(send, bounded_output(stdout), exit)?;
    // Stdout EOF and status have both resolved before joining, so the
    // transport task has finished consuming remote frames.
    process
        .join()
        .await
        .map_err(|_| RecoveryError::Unavailable("runtime recovery command stream failed"))?;
    Ok(output)
}

// formal: blocked — Read at most one byte beyond the output limit. | Tokio AsyncRead | Refuse output whose actual byte count crosses the existing limit. | runtime_recovery::tests::recovery_command_rejects_exit_output_and_identity_failures_without_private_diagnostics
async fn bounded_output(reader: impl AsyncRead + Unpin) -> Result<Vec<u8>, RecoveryError> {
    let mut bytes = Vec::new();
    reader
        .take(IO_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| RecoveryError::Unavailable("runtime recovery command output failed"))?;
    if !recovery_output_fits(bytes.len()) {
        return Err(RecoveryError::Rejected(
            "runtime recovery command output exceeds its bound",
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_binding_projection_preserves_all_fields() {
        let first = PodBinding {
            sandbox_name: "sandbox".into(),
            sandbox_uid: "sandbox-uid".into(),
            pod_name: "pod".into(),
            pod_uid: "pod-uid".into(),
            pod_ip: "0.0.0.1".parse().unwrap(),
            runtime_generation: Some(7),
            runtime_container_id: Some("container".into()),
            runtime_restart_count: Some(0),
        };
        assert!(same_retained_binding(&first, &first));
        for changed in [
            PodBinding {
                sandbox_name: "other".into(),
                ..first.clone()
            },
            PodBinding {
                sandbox_uid: "other".into(),
                ..first.clone()
            },
            PodBinding {
                pod_name: "other".into(),
                ..first.clone()
            },
            PodBinding {
                pod_uid: "other".into(),
                ..first.clone()
            },
            PodBinding {
                pod_ip: "::1".parse().unwrap(),
                ..first.clone()
            },
            PodBinding {
                pod_ip: "0.0.1.1".parse().unwrap(),
                ..first.clone()
            },
            PodBinding {
                runtime_generation: None,
                ..first.clone()
            },
            PodBinding {
                runtime_container_id: None,
                ..first.clone()
            },
            PodBinding {
                runtime_restart_count: Some(1),
                ..first.clone()
            },
        ] {
            assert!(!same_retained_binding(&first, &changed));
        }
        let ipv6 = PodBinding {
            pod_ip: "2001:db8:0:1::1".parse().unwrap(),
            ..first.clone()
        };
        let other_ipv6 = PodBinding {
            pod_ip: "2001:db8:0:2::1".parse().unwrap(),
            ..first
        };
        assert!(same_retained_binding(&ipv6, &ipv6));
        assert!(!same_retained_binding(&ipv6, &other_ipv6));
    }
}
