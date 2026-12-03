use super::*;
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};

impl NativeBackend {
    pub(super) async fn fence_numbered_transition(
        &self,
        handle: &RuntimeHandle,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        let rows = self.row.lock().await;
        let row = rows.as_ref().ok_or_else(absent)?;
        let permits = self.numbered_permits.lock().unwrap();
        if &row.observation.handle != handle
            || &permit.runtime != handle
            || permits
                .get(&permit.operation_id)
                .is_none_or(|(recorded, _)| recorded != permit)
        {
            return Err(absent());
        }
        let current = self.proof_revision.load(Ordering::SeqCst);
        if permit.resource_version == current.to_string() {
            self.proof_revision.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    pub(super) async fn prepare_numbered_transition(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        operation_id: &str,
        action: RuntimeTransitionAction,
    ) -> layer3_adapter::Result<RuntimeTransitionPermit> {
        let rows = self.row.lock().await;
        let row = rows.as_ref().ok_or_else(absent)?;
        if row.observation.handle != *handle || row.request != *request {
            return Err(absent());
        }
        let proposed = RuntimeTransitionPermit {
            runtime: handle.clone(),
            generation: row.observation.generation,
            controller_uid: "member-uid".into(),
            resource_version: self.proof_revision.load(Ordering::SeqCst).to_string(),
            operation_id: operation_id.to_owned(),
            action,
        };
        let mut permits = self.numbered_permits.lock().unwrap();
        if let Some((prior, source)) = permits.get(operation_id) {
            let mut refreshed = prior.clone();
            if action == RuntimeTransitionAction::Suspend {
                refreshed
                    .resource_version
                    .clone_from(&proposed.resource_version);
            }
            if refreshed != proposed || source != request {
                return Err(absent());
            }
        }
        permits.insert(operation_id.to_owned(), (proposed.clone(), request.clone()));
        Ok(proposed)
    }

    pub(super) fn verify_numbered_transition(
        &self,
        handle: &RuntimeHandle,
        source: &ProviderSandboxRequest,
        permit: &RuntimeTransitionPermit,
        action: RuntimeTransitionAction,
    ) -> layer3_adapter::Result<()> {
        let permits = self.numbered_permits.lock().unwrap();
        if permit.runtime != *handle
            || permit.action != action
            || permit.resource_version != self.proof_revision.load(Ordering::SeqCst).to_string()
            || permits
                .get(&permit.operation_id)
                .is_none_or(|(recorded, original)| recorded != permit || original != source)
        {
            return Err(absent());
        }
        Ok(())
    }
}
