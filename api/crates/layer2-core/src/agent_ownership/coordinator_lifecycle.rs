//! Drain and failure-revocation transitions for `OwnershipCoordinator`.
use super::*;

impl OwnershipCoordinator {
    pub fn stop_admission(&self) {
        {
            let _deadline = self.member_deadline.lock().unwrap();
            self.draining.store(true, Ordering::Release);
            self.withdraw_membership();
            self.lifecycle.send_if_modified(|state| {
                if *state == Lifecycle::Serving {
                    *state = Lifecycle::Draining;
                    true
                } else {
                    false
                }
            });
        }
        if self.contains_failures() {
            for authority in self
                .owned
                .lock()
                .unwrap()
                .values()
                .filter_map(|slot| slot.authority.as_ref())
            {
                authority.revoke_for("manager_drain");
            }
        }
    }

    pub async fn begin_drain(&self) -> Vec<Arc<Authority>> {
        if self
            .prepare_drain(Instant::now() + Duration::from_secs(23))
            .await
            .is_err()
        {
            self.fail().await;
        }
        let owned = self.owned().await;
        for authority in &owned {
            authority.revoke_for("manager_drain");
        }
        owned
    }

    pub async fn fail(&self) {
        {
            let _deadline = self.member_deadline.lock().unwrap();
            self.failed.send_replace(true);
            self.lifecycle.send_replace(Lifecycle::Failed);
            self.withdraw_membership();
        }
        for authority in self
            .owned
            .lock()
            .unwrap()
            .values()
            .filter_map(|slot| slot.authority.as_ref())
        {
            authority.revoke_for("manager_failure");
        }
    }
}
