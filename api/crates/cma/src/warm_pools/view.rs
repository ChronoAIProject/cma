use super::{NativePoolStatus, PoolTarget, WarmPoolView};

impl PoolTarget {
    pub(super) fn has_confirmed_retirement_drain(&self) -> bool {
        self.retiring
            && self.binding.is_some()
            && self.target_replicas == 0
            && self.applied_revision == self.revision
            && self.error.is_none()
            && self.reconciliation_failure.is_none()
    }

    pub fn view(&self, live: Option<&NativePoolStatus>, available: bool) -> WarmPoolView {
        self.view_with_retirement_absence(live, available, false)
    }

    pub fn view_with_retirement_absence(
        &self,
        live: Option<&NativePoolStatus>,
        available: bool,
        pool_absent: bool,
    ) -> WarmPoolView {
        let exact = live.filter(|status| self.binding.as_ref() == Some(&status.binding));
        let drained_absence =
            available && pool_absent && live.is_none() && self.has_confirmed_retirement_drain();
        let observed = drained_absence
            || exact.is_some_and(|status| {
                status.observed && status.desired_replicas == self.target_replicas
            });
        let ready = if drained_absence {
            Some(0)
        } else {
            exact
                .filter(|_| observed)
                .map(|status| status.ready_replicas)
        };
        let applied = self.applied_revision == self.revision;
        let at_zero = self.target_replicas == 0 && ready == Some(0);
        let retirement_pending = self
            .reconciliation_failure
            .as_ref()
            .is_some_and(super::failure::is_pending_retirement);
        let status = if !available || (self.error.is_some() && !retirement_pending) {
            "unavailable"
        } else if !applied || !observed || retirement_pending {
            "pending"
        } else {
            match (self.target_replicas, ready) {
                (0, Some(0)) => "disabled",
                (target, Some(count)) if target > 0 && count >= target => "ready",
                _ => "pending",
            }
        };
        // A later retirement error can hold the pool definition and its homes
        // while the applied zero target and exact provider observation still
        // confirm the spare capacity is drained.
        let retirement_status = self.retiring.then(|| {
            if available && applied && at_zero && !retirement_pending {
                "drained".into()
            } else {
                "pending".into()
            }
        });
        WarmPoolView {
            id: self.id.clone(),
            revision: self.revision as u64,
            image: self.plan.spec.image.uri.clone(),
            config_sha256: self.plan.config_sha256.clone(),
            cpu_millis: self.plan.spec.cpu_millis,
            memory_mib: self.plan.spec.memory_mib,
            target_replicas: self.target_replicas,
            provider_target_replicas: if drained_absence {
                Some(0)
            } else {
                exact.map(|status| status.desired_replicas)
            },
            ready_replicas: ready,
            observed,
            status: status.into(),
            retirement_status,
            resource_name: self.binding.as_ref().map(|binding| binding.name.clone()),
            error: self.error.clone().or_else(|| {
                if !available {
                    Some("Native warm pool inventory is unavailable.".into())
                } else if self.applied_revision == self.revision
                    && self.target_replicas > 0
                    && ready == Some(0)
                {
                    Some("Native provider reports zero Ready members; the pool is degraded.".into())
                } else {
                    None
                }
            }),
            reconciliation_failure: self.reconciliation_failure.clone(),
            machine: self.machine,
            current_runtime: None,
        }
    }
}
