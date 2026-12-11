//! Projection of a stored target row into the controller's record.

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
                let binding = doc.binding.as_ref().ok_or_else(|| {
                    WarmPoolV2Error::Store("pool has no stored configuration or binding".into())
                })?;
                let config = self.planner.plan(&binding.spec)?.configuration;
                if config.config_sha256 != doc.target.pool_id
                    || binding.config_sha256 != doc.target.pool_id
                    || config.pod_policy != binding.pod_policy
                {
                    return Err(WarmPoolV2Error::Store(
                        "stored pool binding differs from its configuration".into(),
                    ));
                }
                config
            }
        };
        Ok(PoolTargetRecord {
            prepared_slots: doc.prepared_slots.unwrap_or(0),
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

impl super::AdminPoolWrite {
    pub(super) fn kind(
        &self,
    ) -> Result<crate::store::warm_pools_v2::AdminPoolWriteKind, WarmPoolV2Error> {
        use crate::store::warm_pools_v2::AdminPoolWriteKind;
        use crate::warm_pools_v2::admin_service::{CONFIGURE_ROUTE, RECONCILE_ROUTE, RESIZE_ROUTE};
        Ok(match self.route {
            CONFIGURE_ROUTE => {
                let config = self.configuration.as_ref().ok_or_else(|| {
                    WarmPoolV2Error::Plan("missing warm pool configuration".into())
                })?;
                AdminPoolWriteKind::Create {
                    prepared_slots: self.prepared_slots,
                    image: config.spec.image.uri.clone(),
                    lane: self.lane,
                    target_replicas: self.target_replicas.unwrap_or(0),
                    isolation_profile_sha256: self.isolation_profile_sha256.clone(),
                }
            }
            RESIZE_ROUTE => AdminPoolWriteKind::Resize {
                target_replicas: self.target_replicas.unwrap_or(0),
            },
            RECONCILE_ROUTE => AdminPoolWriteKind::Reconcile,
            _ => {
                return Err(WarmPoolV2Error::Plan(
                    "unknown warm pool admin operation".into(),
                ))
            }
        })
    }
}
