//! Lifetime ownership for participation and interrupted-admission repair.
use super::{
    config,
    drain::Control,
    membership::{Membership, Worker},
    partition::Partitions,
    store::Store,
};
use crate::startup::{Refusal, StartupCheck};
use crate::{
    http::ManagementState,
    ingress::routing_store::{AdmissionError, PlanStore, RecoveryPage},
    Config,
};
use std::{future::Future, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{sync::Notify, task::JoinHandle};

const REPAIR_BASE_DELAY: Duration = Duration::from_millis(250);
const REPAIR_MAX_DELAY: Duration = Duration::from_secs(5);

pub(crate) struct Runtime {
    pub partitions: Partitions,
    _membership: Worker,
    repair: JoinHandle<()>,
}
impl Runtime {
    pub async fn verify_legacy(
        state: &ManagementState,
        origin: &str,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if state.records.database().is_some() {
            let store = Store::new((*state.records).clone(), state.master_keys.clone())?;
            super::protocol::enforce(&store, origin, false)
                .await
                .map_err(|error| match error {
                    super::Error::Corrupt => "replica protocol floor or retained replica membership requires CMAEG_REPLICAS_ENABLED=true and a compatible deployment identity",
                    _ => "cannot verify absence of replica protocol floor and membership; refusing non-replica startup",
                }).map_err(Refusal::reason)?;
        }
        Ok(())
    }

    pub async fn start(
        config: &Config,
        state: &ManagementState,
        control: Control,
        local_address: Option<SocketAddr>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        state.readiness.require_replica_membership();
        let database = state.records.database().ok_or_else(|| {
            Refusal::reason("replica mode requires direct Mongo (CMAEG_MONGODB_URI)")
        })?;
        let store = Store::new((*state.records).clone(), state.master_keys.clone())?;
        tokio::time::timeout(
            config::STORE_TIMEOUT,
            crate::records::mongo::verify_replicas(&database),
        )
        .await
        .check("verify replica journal marker and discovery indexes (Mongo timeout)")?
        .check("verify replica journal marker and discovery indexes (eg_schema_migrations, eg_connection_records, eg_interaction_records)")?;
        let address = config::direct_address(local_address).map_err(Refusal::reason)?;
        if reqwest::Url::parse(&address)?.port() != Some(config.listen.port()) {
            return Err(Refusal::reason("replica advertised port must match gateway listener (CMAEG_REPLICA_ADDRESS, CMAEG_LISTEN)").into());
        }
        super::protocol::enforce(&store, &config.management.public_url, true)
            .await
            .check("verify replica protocol floor (CMAEG_PUBLIC_URL)")?;
        let (membership, worker) = Membership::join(
            store.clone(),
            &config.management.public_url,
            state.readiness.clone(),
            address,
            control.clone(),
        )
        .await
        .check("join replica membership (eg_interaction_records)")?;
        let partitions = Partitions::new(store.clone(), membership);
        let plans = PlanStore::new((*state.records).clone(), state.master_keys.clone())
            .with_admission_queue(std::sync::Arc::new(partitions.clone()));
        super::backfill::run(&store, &plans, &partitions.membership.deployment)
            .await
            .check("recover legacy replica admission records")?;
        let repair_wake = partitions.repair_wake();
        let repair = tokio::spawn(run_repair_loop(control, repair_wake, move |cursor| {
            let plans = plans.clone();
            async move { plans.recover_all_page(cursor.as_deref(), 32).await }
        }));
        Ok(Self {
            partitions,
            _membership: worker,
            repair,
        })
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.repair.abort();
    }
}

async fn run_repair_loop<F, Fut>(control: Control, repair_wake: Arc<Notify>, mut fetch_page: F)
where
    F: FnMut(Option<String>) -> Fut,
    Fut: Future<Output = Result<RecoveryPage, AdmissionError>>,
{
    let mut cursor = None;
    let mut delay = REPAIR_BASE_DELAY;
    loop {
        let page = tokio::select! {
            biased;
            _ = control.requested() => break,
            page = fetch_page(cursor.clone()) => page,
        };
        let sleep_for = match page {
            Ok(page) => {
                if !page.issues.is_empty() {
                    tracing::warn!(
                        count = page.issues.len(),
                        "replica admission repair found unreadable retained records"
                    );
                }
                let has_work =
                    !page.plans.is_empty() || !page.issues.is_empty() || page.next_cursor.is_some();
                if page.issues.is_empty() {
                    cursor = page.next_cursor;
                }
                if has_work {
                    delay = REPAIR_BASE_DELAY;
                    REPAIR_BASE_DELAY
                } else {
                    let current = delay;
                    delay = delay.saturating_mul(2).min(REPAIR_MAX_DELAY);
                    current
                }
            }
            Err(_) => {
                tracing::warn!("replica admission repair unavailable; retaining scan cursor");
                delay = REPAIR_BASE_DELAY;
                REPAIR_BASE_DELAY
            }
        };
        tokio::select! {
            biased;
            _ = control.requested() => break,
            _ = repair_wake.notified() => {
                delay = REPAIR_BASE_DELAY;
            }
            _ = tokio::time::sleep(sleep_for) => {}
        }
    }
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
