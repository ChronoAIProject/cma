use futures_util::{future::BoxFuture, FutureExt};
use layer3_adapter::{
    agent_sandbox::{AgentSandboxClient, MetricIdentity},
    HomeVolumeAttachment, Result, RuntimeHandle,
};

#[test]
fn metric_identity_future_is_send_with_local_home_and_runtime() {
    fn observation(
        client: &AgentSandboxClient,
        home: HomeVolumeAttachment,
        runtime: Option<(RuntimeHandle, u64)>,
    ) -> BoxFuture<'_, Result<MetricIdentity>> {
        async move {
            let runtime = runtime
                .as_ref()
                .map(|(handle, generation)| (handle, *generation));
            client.metric_identity(&home, runtime).await
        }
        .boxed()
    }

    let _ = observation;
}
