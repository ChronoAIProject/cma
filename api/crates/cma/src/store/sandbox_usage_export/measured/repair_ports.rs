use super::{corrupt, record_error, transaction, unavailable, CaptureStore, SandboxStoreError};
use cma_usage::measured_repair::{self, MeasuredRepairContext, MeasuredRepairError};

pub(crate) use cma_usage::measured_repair::MeasuredRepair;

impl CaptureStore {
    // formal: core — Use the exact request, lease holder and original work-authority commit adapter. | cma_usage::measured_repair_rules::measured_repair_request_plan
    pub(crate) async fn repair_measured(
        &self,
        request: &MeasuredRepair,
        apply: bool,
    ) -> Result<bool, SandboxStoreError> {
        measured_repair::repair_measured(
            self,
            request,
            apply,
            MeasuredRepairContext {
                publication: self.measured_publication_context(),
                member: self.measured_member.as_deref(),
            },
            transaction::commit_measured,
        )
        .await
        .map_err(|error| match error {
            MeasuredRepairError::Unavailable => unavailable("measured repair unavailable"),
            MeasuredRepairError::Corrupt => corrupt(),
            MeasuredRepairError::Conflict => SandboxStoreError::Conflict,
            MeasuredRepairError::AllocatedRecord => super::super::corrupt(),
            MeasuredRepairError::Record(error) => record_error(error),
            MeasuredRepairError::Authority(error) => error,
            MeasuredRepairError::Publication(error) => match super::publish::publish_error(error) {
                super::TransactionEventError::Domain(error) => error,
                super::TransactionEventError::Driver(error) => unavailable(error),
            },
        })
    }
}
