//! Fixed, bounded monitoring reads; no caller-supplied query language.
mod export;

use cma_sandbox_contract::sandbox_metrics as contract;
pub use export::{decode_export, decode_raw_export, selector};

pub use contract::{
    label, PhysicalSeries, RawPhysicalSeries, RawSample, ReportingExport, Sample, SourceMetric,
    REPORT_SOURCE, SOURCE_JOB, VOLUME_IDENTITY_KIND, VOLUME_UID_LABEL,
};

#[derive(Clone, Debug)]
pub struct Selection {
    pub cluster: String,
    pub namespace: String,
    pub names: Vec<String>,
    pub metric: SourceMetric,
    pub from: u64,
    pub to: u64,
}
impl Selection {
    // formal: blocked — Preserve validation and map the contract error at the adapter boundary. | error conversion | The contract validation and error conversion need cross-crate proof evidence. | sandbox_contract_compatibility::metrics_errors_keep_the_adapter_variants_and_messages
    pub fn validate(&self) -> crate::Result<()> {
        self.as_contract().validate().map_err(Into::into)
    }

    // formal: no decision — Borrow the six input fields without changing their values.
    fn as_contract(&self) -> contract::Selection<'_> {
        contract::Selection {
            cluster: &self.cluster,
            namespace: &self.namespace,
            names: &self.names,
            metric: self.metric,
            from: self.from,
            to: self.to,
        }
    }
}

impl From<contract::MetricsExportError> for crate::AdapterError {
    // formal: blocked — Preserve the adapter error variant and message for each contract refusal. | error mapping | The public adapter error holds opaque owned strings and the conversion must preserve both variants. | sandbox_contract_compatibility::metrics_errors_keep_the_adapter_variants_and_messages
    fn from(error: contract::MetricsExportError) -> Self {
        match error {
            contract::MetricsExportError::InvalidSelection => Self::Rejected(error.to_string()),
            contract::MetricsExportError::InvalidResponse => Self::Unavailable(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests;

pub use cma_sandbox_adapter::monitoring_transport::MetricsTransport;
use cma_sandbox_adapter::monitoring_transport::{
    MetricsClient as TransportClient, MetricsTransportError,
};

use crate::{AdapterError, Result};

#[derive(Clone)]
pub struct MetricsClient(TransportClient);

impl MetricsClient {
    // formal: no decision — Store the new transport client in the Layer 3 wrapper.
    pub fn new(transport: MetricsTransport) -> Self {
        Self(TransportClient::new(transport))
    }

    // formal: blocked — Construct the validated monitoring transport with the original diagnostics. | Cross-crate Adapter URL and HTTP client construction | Forward the original base to the constructor that calls monitoring_base_allowed. | monitoring_transport_base_refusals_keep_the_adapter_diagnostics
    pub fn internal(base: &str) -> Result<Self> {
        TransportClient::internal(base)
            .map(Self)
            .map_err(transport_error)
    }

    // formal: blocked — Forward the original selection to the chart export. | Cross-crate Adapter HTTP transport and Layer 3 error mapping | Borrow the complete selection and preserve the typed diagnostic. | monitoring_transport_proxy_preserves_status_and_header_policy
    pub async fn export(&self, selection: &Selection) -> Result<Vec<PhysicalSeries>> {
        self.0
            .export(&selection.as_contract())
            .await
            .map_err(transport_error)
    }

    // formal: blocked — Forward the original selection to the reporting export. | Cross-crate Adapter HTTP transport and Layer 3 error mapping | Borrow the complete selection and preserve the typed diagnostic. | metrics_errors_keep_the_adapter_variants_and_messages
    pub async fn export_reporting(&self, selection: &Selection) -> Result<ReportingExport> {
        self.0
            .export_reporting(&selection.as_contract())
            .await
            .map_err(transport_error)
    }

    // formal: blocked — Forward the original selection to the raw export. | Cross-crate Adapter HTTP transport and Layer 3 error mapping | Borrow the complete selection and preserve the typed diagnostic. | measured_production_fixture_preserves_all_four_raw_sources
    pub async fn export_raw(&self, selection: &Selection) -> Result<Vec<RawPhysicalSeries>> {
        self.0
            .export_raw(&selection.as_contract())
            .await
            .map_err(transport_error)
    }
}

// formal: blocked — Keep the original typed Layer 3 refusal. | AdapterError with owned diagnostics | Preserve both transport diagnostics and the existing Contract conversion. | sandbox_contract_compatibility::metrics_errors_keep_the_adapter_variants_and_messages
fn transport_error(error: MetricsTransportError) -> AdapterError {
    match error {
        MetricsTransportError::Rejected(detail) => AdapterError::Rejected(detail.into()),
        MetricsTransportError::Unavailable(detail) => AdapterError::Unavailable(detail.into()),
        MetricsTransportError::Decode(error) => error.into(),
    }
}
