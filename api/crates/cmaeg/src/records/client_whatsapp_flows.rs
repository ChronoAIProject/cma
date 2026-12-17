//! Optional persistent managed WhatsApp Flow storage.
use super::RecordClient;
use crate::records::WhatsappFlowsReadiness;
use std::time::Duration;

pub(crate) async fn probe_whatsapp_flows_with_timeout<F>(
    timeout: Duration,
    probe: F,
) -> WhatsappFlowsReadiness
where
    F: std::future::Future<Output = WhatsappFlowsReadiness>,
{
    tokio::time::timeout(timeout, probe)
        .await
        .unwrap_or(WhatsappFlowsReadiness::Unavailable)
}

impl RecordClient {
    /// Persistent managed Flow custody is isolated from expiring interactions.
    pub(crate) fn whatsapp_flows(mut self) -> Self {
        self.record_path = "/api/v1/gateway/whatsapp-flow-records";
        self.record_kind = crate::records::RecordKind::WhatsappFlow;
        self
    }
    /// Distinguish positively unprovisioned storage from probe timeouts or errors.
    pub(crate) async fn whatsapp_flows_readiness(&self) -> WhatsappFlowsReadiness {
        let Some(database) = &self.database else {
            return WhatsappFlowsReadiness::Unprovisioned;
        };
        probe_whatsapp_flows_with_timeout(
            Duration::from_secs(2),
            database.whatsapp_flows_readiness(),
        )
        .await
    }
    #[cfg(test)]
    pub(crate) async fn whatsapp_flows_ready(&self) -> bool {
        self.whatsapp_flows_readiness().await == WhatsappFlowsReadiness::Ready
    }
}
