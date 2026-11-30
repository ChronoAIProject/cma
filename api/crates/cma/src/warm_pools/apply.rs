use super::*;
use layer3_adapter::{
    agent_sandbox::{NativePoolControl, NativePoolTarget},
    AdapterError,
};

/// The original binding authorized by one authenticated resize revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OperatorResize {
    pub revision: i64,
    pub pool_uid: String,
    pub template_uid: String,
}

impl PoolTarget {
    pub(super) fn operator_resize_applies(&self, binding: &NativePoolBinding) -> bool {
        self.applied_revision < self.revision
            && self.operator_resize.as_ref().is_some_and(|resize| {
                resize.revision == self.revision
                    && resize.pool_uid == binding.uid
                    && resize.template_uid == binding.template_uid
            })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PoolApply {
    Settled,
    ConfigurationDrift,
    Failed,
}

pub(super) async fn reconcile_claimed(
    store: &dyn PoolTargetStore,
    provider: &dyn NativePoolControl,
    mut target: PoolTarget,
    target_fencing: bool,
) -> Result<PoolApply, WarmPoolError> {
    if target.retiring {
        return Err(WarmPoolError::Conflict);
    }
    let result = async {
        if target.binding.is_none() {
            // Keep capacity at zero until the original definitions have durable bindings.
            store.authorize_provider_create(&target).await.map_err(|error| (
                PoolApply::Failed,
                failure::store_error(&target, "authorize_create", error, PoolFailure::apply("create_fence", "The provider creation lease could not be confirmed. Check database availability and retry.")),
            ))?;
            let status = provider
                .configure_planned(&target.plan, 0)
                .await
                .map_err(|error| (PoolApply::Failed, failure::provider_error(&target, "configure", &error, PoolFailure::apply("definition_creation", "The provider could not create the pool definitions. Check controller availability and its pool and template permissions."))))?;
            store.bind(&target, &status.binding).await.map_err(|error| {
                (PoolApply::Failed, failure::store_error(&target, "save_binding", error, PoolFailure::apply("binding_write", "The pool binding could not be saved. Check database availability and the pool record.")))
            })?;
            target.binding = Some(status.binding);
        }
        let binding = target.binding.as_ref().ok_or((
            PoolApply::Failed,
            PoolFailure::apply(
                "missing_binding",
                "The pool binding is missing. Check the recorded target and its pool definitions.",
            ),
        ))?;
        if target_fencing {
            let provider_target = NativePoolTarget {
                target_id: target.id.clone(),
                revision: target.revision,
                replicas: target.target_replicas,
            };
            if target.operator_resize_applies(binding) {
                provider
                    .resize_operator_fenced(binding, &provider_target)
                    .await
            } else {
                provider.resize_fenced(binding, &provider_target).await
            }
        } else {
            provider.resize(binding, target.target_replicas).await
        }
        .map_err(|error| resize_failure(&target, &error))?;
        Ok(())
    };
    let (outcome, message) = match tokio::time::timeout(Duration::from_secs(30), result).await {
        Ok(Ok(())) => {
            store.finish(&target, true).await?;
            telemetry::applied(&target, true);
            return Ok(PoolApply::Settled);
        }
        Ok(Err(failure)) => failure,
        Err(_) => (
            PoolApply::Failed,
            PoolFailure::apply("timeout", "Applying pool capacity timed out. Check controller and database latency while reconciliation retries."),
        ),
    };
    if message.reason == "timeout" || message.reason == "missing_binding" {
        failure::report(&target, "apply", message.reason, message.reason);
    }
    store.finish_with_failure(&target, message).await?;
    telemetry::applied(&target, false);
    Ok(outcome)
}

fn resize_failure(target: &PoolTarget, error: &AdapterError) -> (PoolApply, PoolFailure) {
    let outcome = if *error == AdapterError::NativePoolConfigurationDrift {
        PoolApply::ConfigurationDrift
    } else {
        PoolApply::Failed
    };
    let failure = failure::provider_error(
        target,
        "resize",
        error,
        PoolFailure::apply("capacity_unconfirmed", "The provider did not confirm the requested capacity. Check controller health and the recorded pool binding."),
    );
    (outcome, failure)
}
