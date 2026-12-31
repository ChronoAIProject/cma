//! Short-lived physical proof continuity, separate from customer assignments.
use super::{decode, encode, expires, unavailable, CONTROL};
use crate::pool::DB_DEADLINE;
use crate::sandbox_metrics::{Binding, Infrastructure, MetricsError, Result};
use crate::{metric_bindings, transaction_scope as tx, ReportingStore};
use mongodb::bson::{doc, DateTime};
use std::collections::BTreeSet;

use super::diagnostic_store_plan::{diagnostic_continuity, diagnostic_infrastructure};
use crate::diagnostic_bindings_rules::{
    diagnostic_assignment_clear, diagnostic_batch_allowed, diagnostic_expiry, diagnostic_revision,
};
use crate::diagnostic_keys::diagnostic_key;

impl ReportingStore {
    // formal: core — MongoDB transactions and the supplied circuit read follow the proved batch admission. | diagnostic_bindings_rules::diagnostic_batch_allowed
    pub async fn diagnostic_bindings(
        &self,
        holder: &str,
        candidates: Vec<Binding>,
        check_circuit: impl FnOnce() -> Result<()>,
    ) -> Result<Vec<Binding>> {
        if !diagnostic_batch_allowed(candidates.len()) {
            return Err(MetricsError::Busy);
        }
        check_circuit()?;
        tx::run(
            &self.client,
            (self, holder, &candidates),
            |&(store, holder, candidates), session| {
                Box::pin(async move {
                    let bindings = store
                        .diagnostic_bindings_in_session(candidates, session)
                        .await?;
                    store
                        .fence_control_transaction("diagnostics", holder, session)
                        .await?;
                    Ok(bindings)
                })
            },
            self.transaction_policy,
        )
        .await
    }

    // formal: core — MongoDB decodes active keys and prior bindings, then applies the verified assignment, continuity and expiry rules. | diagnostic_bindings_rules::diagnostic_assignment_clear | diagnostic_identity::diagnostic_start | diagnostic_bindings_rules::diagnostic_expiry
    async fn diagnostic_bindings_in_session(
        &self,
        candidates: &[Binding],
        session: &mut mongodb::ClientSession,
    ) -> tx::Result<Vec<Binding>> {
        let keys: Vec<_> = candidates.iter().map(Binding::physical_key).collect();
        let mut cursor = self
            .collection(metric_bindings::COLLECTION)
            .find(doc! {"active_physical":{"$in":keys.as_slice()}})
            .projection(doc! {"active_physical":1})
            .session(&mut *session)
            .max_time(DB_DEADLINE)
            .await
            .map_err(tx::mongo)?;
        let mut assigned = BTreeSet::new();
        while let Some(d) = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(tx::mongo)?
        {
            assigned.insert(
                d.get_str("active_physical")
                    .map_err(unavailable)?
                    .to_owned(),
            );
        }
        let assigned: Vec<_> = assigned.into_iter().collect();
        let mut result = Vec::new();
        for (binding, physical) in candidates.iter().zip(keys.iter()) {
            if !diagnostic_assignment_clear(&assigned, physical) {
                continue;
            }
            let mut binding = binding.clone();
            let key = diagnostic_key(physical);
            let retained: Option<Binding> = self
                .collection(CONTROL)
                .find_one(doc! {"_id":&key})
                .session(&mut *session)
                .max_time(DB_DEADLINE)
                .await
                .map_err(tx::mongo)?
                .map(|document| decode(&document))
                .transpose()?;
            diagnostic_continuity(retained.as_ref(), &mut binding);
            self.collection(CONTROL)
                .replace_one(
                    doc! {"_id":&key},
                    doc! {
                        "_id":key,
                        "document_schema_version":1_i64,
                        "record":encode(&binding)?,
                        "expires_at":diagnostic_expiry_date(binding.observed_at),
                    },
                )
                .upsert(true)
                .session(&mut *session)
                .await
                .map_err(tx::mongo)?;
            result.push(binding);
        }
        Ok(result)
    }

    // formal: core — MongoDB applies the proved revision projection before the existing diagnostics lease fence. | diagnostic_bindings_rules::diagnostic_revision
    pub async fn save_infrastructure(
        &self,
        holder: &str,
        value: &Infrastructure,
        revision: u64,
    ) -> Result<()> {
        tx::run(
            &self.client,
            (self, holder, value, revision),
            |&(store, holder, value, revision), session| {
                Box::pin(async move {
                    store
                        .collection(CONTROL)
                        .replace_one(
                            doc! {"_id":"infrastructure"},
                            doc! {
                                "_id":"infrastructure",
                                "document_schema_version":1_i64,
                                "revision":diagnostic_revision(revision),
                                "record":encode(value)?,
                            },
                        )
                        .upsert(true)
                        .session(&mut *session)
                        .await
                        .map_err(tx::mongo)?;
                    store
                        .fence_control_transaction("diagnostics", holder, session)
                        .await
                })
            },
            self.transaction_policy,
        )
        .await
    }

    // formal: core — MongoDB reads a retained infrastructure record for the proved revision and freshness rules. | diagnostic_bindings_rules::diagnostic_revision | diagnostic_freshness::infrastructure_read
    pub async fn infrastructure_at(
        &self,
        session: &mut mongodb::ClientSession,
        revision: u64,
        at: u64,
    ) -> Result<Infrastructure> {
        let retained = self
            .collection(CONTROL)
            .find_one(doc! {"_id":"infrastructure","revision":diagnostic_revision(revision)})
            .max_time(DB_DEADLINE)
            .session(session)
            .await
            .map_err(unavailable)?
            .map(|document| decode(&document))
            .transpose()?;
        Ok(diagnostic_infrastructure(retained, at))
    }
}

// formal: core — MongoDB's DateTime uses the proved milliseconds. Preserve the original Rust
// overflow check in checked builds. | diagnostic_bindings_rules::diagnostic_expiry
fn diagnostic_expiry_date(observed: u64) -> DateTime {
    let plan = diagnostic_expiry(observed);
    if plan.add_overflow || plan.multiply_overflow {
        // Preserve Rust's original build-profile behavior on invalid timestamps.
        expires(observed + 86_400)
    } else {
        DateTime::from_millis(plan.millis)
    }
}
