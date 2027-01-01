use super::monitoring_transport_policy::{
    monitoring_base_allowed, monitoring_chunk_fits, monitoring_response_allowed, MonitoringBase,
};
use cma_sandbox_contract::sandbox_metrics::{
    decode_export, decode_raw_export, decode_reporting_export, selector, MetricsExportError,
    PhysicalSeries, RawPhysicalSeries, ReportingExport, Selection,
};
use futures_util::StreamExt;
use std::{sync::Arc, time::Duration};

const PROXY: &str = "/api/v1/namespaces/monitoring/services/vmselect-vm-stack-victoria-metrics-k8s-stack:8481/proxy/select/0/prometheus/api/v1/export";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricsTransportError {
    Rejected(&'static str),
    Unavailable(&'static str),
    Decode(MetricsExportError),
}

type Result<T> = std::result::Result<T, MetricsTransportError>;

#[derive(Clone)]
pub enum MetricsTransport {
    Internal {
        client: reqwest::Client,
        base: url::Url,
    },
    KubernetesProxy(kube::Client),
}
#[derive(Clone)]
pub struct MetricsClient {
    transport: MetricsTransport,
    budget: Arc<tokio::sync::Semaphore>,
}
impl MetricsClient {
    // formal: no decision — Keep the supplied transport and allocate the original two permits.
    pub fn new(transport: MetricsTransport) -> Self {
        Self {
            transport,
            budget: Arc::new(tokio::sync::Semaphore::new(2)),
        }
    }
    // formal: blocked — Parse the original URL and construct a no-redirect HTTP client. | url::Url and reqwest::Client | Pass the actual parsed fields into monitoring_base_allowed. | monitoring_transport::monitoring_url_preserves_exact_parsed_components
    pub fn internal(base: &str) -> Result<Self> {
        let base = url::Url::parse(base).map_err(|_| unavailable())?;
        if !monitoring_base_allowed(MonitoringBase {
            scheme: base.scheme(),
            host: base.host_str(),
            username: base.username(),
            password: base.password(),
            path: base.path(),
            query: base.query(),
            fragment: base.fragment(),
        }) {
            return Err(MetricsTransportError::Rejected(
                "monitoring URL must identify the fixed tenant 0 Prometheus base",
            ));
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| unavailable())?;
        Ok(Self::new(MetricsTransport::Internal { client, base }))
    }
    // formal: blocked — Decode the chart response through the bounded monitoring transport. | HTTP streaming and Contract decoding | Use export_decoded with the original decoder. | monitoring_transport::monitoring_exports_share_the_wire_status_and_decoder_boundary
    pub async fn export(&self, selection: &Selection<'_>) -> Result<Vec<PhysicalSeries>> {
        self.export_decoded(selection, decode_export).await
    }
    // formal: blocked — Decode the reporting response through the bounded monitoring transport. | HTTP streaming and Contract decoding | Use export_decoded with the original decoder. | monitoring_transport::monitoring_exports_share_the_wire_status_and_decoder_boundary
    pub async fn export_reporting(&self, selection: &Selection<'_>) -> Result<ReportingExport> {
        self.export_decoded(selection, decode_reporting_export)
            .await
    }
    // formal: blocked — Decode the raw response through the bounded monitoring transport. | HTTP streaming and Contract decoding | Use export_decoded with the original decoder. | monitoring_transport::monitoring_exports_share_the_wire_status_and_decoder_boundary
    pub async fn export_raw(&self, selection: &Selection<'_>) -> Result<Vec<RawPhysicalSeries>> {
        self.export_decoded(selection, decode_raw_export).await
    }
    // formal: blocked — Fetch and decode a bounded monitoring response within the original permit and deadline. | reqwest and kube HTTP streams, Tokio timeout and semaphore | Apply monitoring_response_allowed to the observed status and internal length, then monitoring_chunk_fits before each append. | monitoring_transport::monitoring_exports_share_the_wire_status_and_decoder_boundary
    async fn export_decoded<T>(
        &self,
        selection: &Selection<'_>,
        decode: impl FnOnce(&[u8], &Selection<'_>) -> std::result::Result<T, MetricsExportError>,
    ) -> Result<T> {
        let query = selector(selection).map_err(MetricsTransportError::Decode)?;
        let start = std::time::Instant::now();
        let result = tokio::time::timeout(Duration::from_secs(5), async {
            let _permit = self.budget.acquire().await.map_err(|_| unavailable())?;
            let params = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("match[]", &query)
                .append_pair("start", &selection.from.to_string())
                .append_pair("end", &selection.to.to_string())
                .append_pair("reduce_mem_usage", "1")
                .append_pair("deny_partial_response", "1")
                .finish();
            let mut body = Vec::new();
            match &self.transport {
                MetricsTransport::Internal { client, base } => {
                    let mut url = base.join("api/v1/export").map_err(|_| unavailable())?;
                    url.set_query(Some(&params));
                    let response = client.get(url).send().await.map_err(|_| unavailable())?;
                    if !monitoring_response_allowed(
                        response.status().as_u16(),
                        response.content_length(),
                    ) {
                        return Err(unavailable());
                    }
                    let mut stream = response.bytes_stream();
                    while let Some(chunk) = stream.next().await {
                        let chunk = chunk.map_err(|_| unavailable())?;
                        if !monitoring_chunk_fits(body.len(), chunk.len()) {
                            return Err(unavailable());
                        }
                        body.extend_from_slice(&chunk);
                    }
                }
                MetricsTransport::KubernetesProxy(client) => {
                    use http_body_util::BodyExt;
                    let request = http::Request::get(format!("{PROXY}?{params}"))
                        .body(kube::client::Body::empty())
                        .map_err(|_| unavailable())?;
                    let response = client.send(request).await.map_err(|_| unavailable())?;
                    if !monitoring_response_allowed(response.status().as_u16(), None) {
                        return Err(unavailable());
                    }
                    let mut stream = response.into_body().into_data_stream();
                    while let Some(chunk) = stream.next().await {
                        let chunk = chunk.map_err(|_| unavailable())?;
                        if !monitoring_chunk_fits(body.len(), chunk.len()) {
                            return Err(unavailable());
                        }
                        body.extend_from_slice(&chunk);
                    }
                }
            }
            decode(&body, selection).map_err(MetricsTransportError::Decode)
        })
        .await
        .map_err(|_| unavailable())?;
        tracing::info!(
            elapsed_ms = start.elapsed().as_millis() as u64,
            success = result.is_ok(),
            identities = selection.names.len(),
            "sandbox metrics upstream read"
        );
        result
    }
}
// formal: no decision — Return the original transport failure class.
fn unavailable() -> MetricsTransportError {
    MetricsTransportError::Unavailable("bounded monitoring source unavailable")
}
