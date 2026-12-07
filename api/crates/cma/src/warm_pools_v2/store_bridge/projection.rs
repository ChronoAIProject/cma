//! Projection of a stored target row into the controller's record.
use layer3_adapter::agent_sandbox::NativePoolSpec;

use super::WarmPoolV2StoreBridge;
use crate::store::warm_pools_v2::WarmPoolTargetDoc;
use crate::warm_pools_v2::ports::{PoolTargetRecord, WarmPoolV2Error};

impl WarmPoolV2StoreBridge {
    pub(super) fn project_target(
        &self,
        doc: WarmPoolTargetDoc,
    ) -> Result<PoolTargetRecord, WarmPoolV2Error> {
        let configuration = match doc.configuration {
            Some(config) => config,
            None => {
                let spec = NativePoolSpec {
                    cold_canary: false,
                    generation: 0,
                    image: layer3_adapter::released_image(doc.image.clone()),
                    cpu_millis: self.default_capacity.cpu_millis,
                    memory_mib: self.default_capacity.memory_mib,
                    home: self.default_home.clone(),
                };
                self.planner.plan(&spec)?.configuration
            }
        };
        Ok(PoolTargetRecord {
            target: doc.target,
            configuration,
            binding: doc.binding,
            last_reconciliation_failure: doc.last_error,
            revision: doc.revision,
            last_op_fence: doc.last_op_fence,
            reconcile_requested: doc.reconcile_requested,
        })
    }
}
