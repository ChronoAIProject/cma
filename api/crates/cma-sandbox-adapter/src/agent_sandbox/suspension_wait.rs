//! Wait for removal of the original Pod and confirm the suspended provider member.
use std::{future::Future, time::Duration};

use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, Api};

use super::suspension_policy::{
    must_recheck_suspension, suspension_owner_matches, suspension_poll_action, SuspensionPollAction,
};

// formal: blocked — Observe the original suspended member and its Pod under the existing deadline. | Kubernetes parallel reads and Tokio clock and sleep | Preserve the initial observation, periodic read order, original owner check and final member confirmation. | native_suspend_handoff::pod_absence_reconfirms_the_actual_suspended_member
pub async fn wait_suspended_member<E, ReadFuture>(
    pods: &Api<Pod>,
    name: &str,
    uid: &str,
    desired: &DynamicObject,
    initial: Option<DynamicObject>,
    read_sandbox: impl Fn() -> ReadFuture,
    matches: impl Fn(&DynamicObject, &DynamicObject) -> Result<(), E>,
    api_error: impl Fn(kube::Error) -> E,
    unavailable: impl Fn(&'static str) -> E,
    refresh_delay: impl Fn(Duration) -> Duration,
) -> Result<DynamicObject, E>
where
    ReadFuture: Future<Output = Result<Option<DynamicObject>, E>> + Send,
{
    tokio::time::timeout(Duration::from_secs(120), async {
        let started = tokio::time::Instant::now();
        let mut last_sandbox_check = started;
        let mut verified = match initial {
            Some(actual) => {
                matches(&actual, desired)?;
                Some((actual, true))
            }
            None => None,
        };
        loop {
            let recheck_sandbox = must_recheck_suspension(
                verified.is_some(),
                last_sandbox_check.elapsed().as_nanos(),
            );
            let (actual, fresh_on_iter, pod) = if recheck_sandbox {
                let (actual, pod) = tokio::join!(read_sandbox(), pods.get_opt(name));
                let actual = actual?.ok_or_else(|| unavailable("Suspended Sandbox is absent"))?;
                matches(&actual, desired)?;
                last_sandbox_check = tokio::time::Instant::now();
                (actual, true, pod.map_err(&api_error)?)
            } else {
                let (actual, fresh) = verified
                    .take()
                    .expect("verified Sandbox present when skipping recheck");
                (actual, fresh, pods.get_opt(name).await.map_err(&api_error)?)
            };
            let still_owned = pod.as_ref().is_some_and(|pod| {
                pod.metadata
                    .owner_references
                    .as_ref()
                    .is_some_and(|owners| {
                        owners
                            .iter()
                            .any(|owner| suspension_owner_matches(&owner.uid, uid))
                    })
            });
            match suspension_poll_action(still_owned, fresh_on_iter, recheck_sandbox, pod.is_some())
            {
                SuspensionPollAction::Complete => return Ok(actual),
                SuspensionPollAction::ConfirmMember => {
                    let actual = read_sandbox()
                        .await?
                        .ok_or_else(|| unavailable("Suspended Sandbox is absent"))?;
                    matches(&actual, desired)?;
                    return Ok(actual);
                }
                SuspensionPollAction::Wait => {
                    verified = Some((actual, false));
                    tokio::time::sleep(refresh_delay(started.elapsed())).await;
                }
            }
        }
    })
    .await
    .map_err(|_| unavailable("Sandbox suspension is waiting for Pod removal"))?
}
