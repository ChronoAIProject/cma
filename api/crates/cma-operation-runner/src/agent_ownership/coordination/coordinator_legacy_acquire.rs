use super::*;
use crate::agent_ownership::coordination::receiver_diagnostics::acquisition_refused;

impl OwnershipCoordinator {
    pub(super) async fn acquire_legacy(
        &self,
        id: &AgentId,
        target: Option<&AgentPlacementTarget>,
    ) -> Result<Option<Arc<Authority>>, OwnershipError> {
        if !self.is_ready() {
            acquisition_refused("coordinator_not_ready");
            return Err(OwnershipError::Stale);
        }
        // Serialize local acquisitions per Agent, including uncertain retries,
        // without holding the owned-map lock across IO or blocking unrelated
        // Agents. Only the store CAS grants authority between processes.
        let _acquisition = self.acquisition.read().await;
        let _agent_lock = self.agent_acquisitions.lock(id).await;
        if !self.is_ready() {
            acquisition_refused("coordinator_not_ready_after_lock");
            return Err(OwnershipError::Stale);
        }
        let (old, existing) = self
            .owned
            .lock()
            .unwrap()
            .get(id)
            .map(|slot| (slot.authority.clone(), slot.acquisition.clone()))
            .unwrap_or_default();
        let cancelled = match old {
            Some(authority) if authority.is_current() => {
                return Self::match_acquired_parent(authority, target)
            }
            Some(authority) if authority.receiver_cancelled() => Some(authority),
            Some(_) => {
                acquisition_refused("retained_authority_stale");
                return Err(OwnershipError::Stale);
            }
            None => None,
        };
        let until = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        let mut completion = match &cancelled {
            Some(old) => match old.cleanup.try_lock() {
                Ok(state) => Some(state),
                Err(_) => {
                    acquisition_refused("receiver_cleanup_busy");
                    return Ok(None);
                }
            },
            None => None,
        };
        let (operation, may_publish) = match existing {
            Some(operation) => {
                if target.is_some_and(|target| {
                    !Self::matches_captured_placement(target, operation.placement_target())
                }) {
                    return Ok(None);
                }
                (operation, false)
            }
            None => match self.start_acquisition_for(id, cancelled.as_ref(), target) {
                Some(operation) => (operation, true),
                None => return Ok(None),
            },
        };
        let result = self
            .join_acquisition(
                id,
                &operation,
                completion.as_deref_mut(),
                may_publish,
                None,
                until,
            )
            .await?;
        if self.is_ready() {
            Ok(result)
        } else {
            acquisition_refused("coordinator_not_ready_after_store");
            Err(OwnershipError::Stale)
        }
    }
}
