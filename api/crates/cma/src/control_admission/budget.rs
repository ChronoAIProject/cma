use std::sync::Arc;

use cma_kit_http::stage::{StageBudget, StageRefusal};

use super::{Class, ControlAdmissionConfig, Refusal};

pub(crate) type StagePermit = cma_kit_http::stage::StagePermit<2>;

pub(crate) struct ResourceBudget(Arc<StageBudget<2>>);

impl ResourceBudget {
    pub(crate) fn new(config: ControlAdmissionConfig) -> Arc<Self> {
        Arc::new(Self(StageBudget::new(
            [config.stop_credits, config.delete_credits],
            config.max_callers,
        )))
    }

    pub(crate) async fn stage(
        &self,
        caller: &str,
        target: &str,
        class: Class,
        demand: u32,
    ) -> Result<StagePermit, Refusal> {
        self.0
            .stage(identity(caller), identity(target), class.index(), demand)
            .await
            .map_err(|error| match error {
                StageRefusal::Duplicate => Refusal::Caller(1),
                StageRefusal::Capacity => Refusal::Capacity,
            })
    }

    #[cfg(test)]
    pub(crate) fn try_stage(
        &self,
        caller: &str,
        target: &str,
        class: Class,
        demand: u32,
    ) -> Result<StagePermit, Refusal> {
        use futures_util::FutureExt;
        self.stage(caller, target, class, demand)
            .now_or_never()
            .ok_or(Refusal::Capacity)?
    }
}

pub(super) fn identity(value: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(value.as_bytes()).into()
}
