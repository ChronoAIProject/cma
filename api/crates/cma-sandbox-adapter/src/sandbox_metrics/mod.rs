//! Fixed, bounded monitoring reads; no caller-supplied query language.
mod export;
mod transport;

use cma_sandbox_contract::sandbox_metrics as contract;
pub use export::{decode_export, decode_raw_export, selector};
pub use transport::{MetricsClient, MetricsTransport};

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
