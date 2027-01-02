use super::child_error;
use crate::sandbox::native_retire::{
    original_home_targets, original_native_runtime_id, retirement_home_payload_covers,
};
use crate::store::outbox_debts::{
    decode_migrated_credential, CredentialTarget, DebtPayload, HomeReleaseTarget,
};
use crate::store::sandbox_transactions::ApplyError;
use cma_core_store::sandbox_storage::retirement_parent_custody::rules::{
    dispatched_home_history_allows_release, home_release_pending,
};
use layer2_core::sandbox::{Sandbox, SandboxHome};
use layer2_core::CompensationDebtKind;
use mongodb::bson::Document;
use std::collections::BTreeSet;

#[derive(Default)]
pub(in crate::store::native_retirement_action) struct HistoricalObligations {
    keys: BTreeSet<String>,
    pub(in crate::store::native_retirement_action) credential: Vec<CredentialTarget>,
    pub(in crate::store::native_retirement_action) unobserved_mint: bool,
    pub(in crate::store::native_retirement_action) original_mint: bool,
    homes: Vec<Document>,
}

impl HistoricalObligations {
    pub(in crate::store::native_retirement_action) fn covers_credential_key(
        &self,
        key: &str,
        generation: Option<u64>,
        generation_count: usize,
    ) -> bool {
        let targets: BTreeSet<_> = self
            .credential
            .iter()
            .filter(|target| {
                matches!(target, CredentialTarget::Key { provider_key_id, .. } if provider_key_id == key)
            })
            .collect();
        generation_count <= 1
            && ((generation.is_none() && targets.len() == 1)
                || (targets.is_empty() && self.keys.contains(key)))
    }

    pub(in crate::store::native_retirement_action) fn record(
        &mut self,
        row: &Document,
        kind: CompensationDebtKind,
        original_migrated_release: bool,
    ) -> Result<(), ApplyError> {
        let payload = row.get_document("payload").map_err(child_error)?;
        match kind {
            CompensationDebtKind::HomeStorageRelease => self.homes.push(payload.clone()),
            CompensationDebtKind::ChannelUnbind | CompensationDebtKind::PoolClaimCleanup => {}
            CompensationDebtKind::CredentialRevoke => {
                if row.contains_key("resource_kind") {
                    let targets: Vec<CredentialTarget> = mongodb::bson::deserialize_from_bson(
                        payload
                            .get("targets")
                            .ok_or_else(|| child_error("missing credential targets"))?
                            .clone(),
                    )
                    .map_err(child_error)?;
                    self.credential.extend(targets);
                    return Ok(());
                }
                let DebtPayload::MigratedCredential {
                    mint,
                    key_ids,
                    unobserved,
                } = decode_migrated_credential(row).map_err(child_error)?
                else {
                    return Err(child_error("expected migrated credential debt"));
                };
                if original_migrated_release {
                    self.keys.extend(key_ids);
                    self.unobserved_mint |= unobserved;
                    self.original_mint |= unobserved || mint.is_some();
                }
                self.credential.extend(mint);
            }
        }
        Ok(())
    }

    // formal: blocked — Collect the original unpaid Home targets in read order. | MongoDB BSON and provider Home projections | Pass the original parent status, historical payloads and dispatch to dispatched_home_history_allows_release before home_release_pending schedules the targets. | store::native_retirement_action::transaction::historical::tests::receiptless_home_debt_requires_the_exact_superseded_dispatch
    pub(in crate::store::native_retirement_action) fn unpaid_homes(
        &self,
        sandbox: &Sandbox,
        detached: Option<&SandboxHome>,
        parent: &Document,
    ) -> Result<Vec<HomeReleaseTarget>, ApplyError> {
        let invalid = || child_error("original home obligations are not fully covered");
        let lifecycle = &sandbox.lifecycle;
        let provision = lifecycle.runtime_provision.as_ref();
        let operation_id = sandbox.in_flight_operation().map(|lease| &lease.op_id);
        let mut unpaid = Vec::new();
        let mut native = Vec::new();
        let mut covered_provision = false;
        for home in lifecycle
            .home
            .iter()
            .map(Box::as_ref)
            .chain(
                lifecycle
                    .superseded_homes
                    .iter()
                    .map(|entry| entry.home.as_ref()),
            )
            .chain(detached)
            .filter(|home| !home.released)
        {
            if detached.is_some_and(|fallback| {
                home.receipt.is_none()
                    && home.native_pool.is_none()
                    && home.request == fallback.request
            }) {
                continue;
            }
            home.validate(&sandbox.id).map_err(child_error)?;
            native.extend(original_native_runtime_id(home));
            let prior_home = self.covers("legacy_home", home);
            let mut targets = original_home_targets(home).map_err(child_error)?;
            if targets.is_empty() && !prior_home {
                if lifecycle.home.as_deref() != Some(home) {
                    return Err(invalid());
                }
                let original = dispatched_home(parent, home)?;
                if !dispatched_home_history_allows_release(
                    parent.get_str("status").ok(),
                    &self.homes,
                    &original,
                    retirement_home_payload_covers,
                ) {
                    return Err(invalid());
                }
                targets.push(original);
            }
            for target in targets {
                if let HomeReleaseTarget::Reservation(cleanup) = &target {
                    covered_provision |= provision.is_some_and(|reservation| {
                        reservation.generation == cleanup.request.runtime_generation
                            && operation_id == Some(&reservation.operation_id)
                    });
                }
                if home_release_pending(
                    prior_home,
                    &self.homes,
                    &target,
                    &unpaid,
                    retirement_home_payload_covers,
                    PartialEq::eq,
                ) {
                    unpaid.push(target);
                }
            }
        }
        for runtime in sandbox
            .runtime
            .iter()
            .chain(lifecycle.suspended_runtime.as_deref())
        {
            if !native.contains(&runtime.runtime_id) && !self.covers("legacy_runtime", runtime) {
                return Err(invalid());
            }
        }
        if let Some(reservation) = provision {
            if !covered_provision && !self.covers("legacy_runtime_provision", reservation) {
                return Err(invalid());
            }
        }
        Ok(unpaid)
    }

    fn covers<T: serde::de::DeserializeOwned + PartialEq>(
        &self,
        field: &str,
        expected: &T,
    ) -> bool {
        self.homes
            .iter()
            .filter_map(|payload| payload.get(field))
            .any(|value| {
                mongodb::bson::deserialize_from_bson::<T>(value.clone())
                    .is_ok_and(|observed| &observed == expected)
            })
    }
}

fn dispatched_home(parent: &Document, home: &SandboxHome) -> Result<HomeReleaseTarget, ApplyError> {
    use super::positive_integer;
    use crate::store::outbox_debts::DispatchedHome;
    use crate::store::sandbox_admission::atomic_create::{home_dispatch_matches, HOME_DISPATCH};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    let invalid = || child_error("original Home dispatch does not match the retiring Create");
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        parent
            .get_document("op_lease")
            .map_err(child_error)?
            .clone(),
    )
    .map_err(child_error)?;
    let dispatch = DispatchedHome {
        request: home.request.clone(),
        origin_fence: lease.originating_fence(),
        operation_id: lease.op_id.clone(),
        runtime_generation: positive_integer(parent, "runtime_generation")?,
    };
    if !matches!(
        parent.get_str("status").ok(),
        Some("provisioning" | "failed")
    ) || lease.op_kind != MajorOpKind::ProvisionSandbox
        || !home_dispatch_matches(
            parent.get_document(HOME_DISPATCH).map_err(child_error)?,
            &dispatch.marker().map_err(child_error)?,
        )
    {
        return Err(invalid());
    }
    Ok(HomeReleaseTarget::Dispatched(Box::new(dispatch)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::{
        sandbox::lifecycle::{ActiveOpLease, MajorOpKind},
        SandboxId,
    };
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeScope};
    use mongodb::bson::{doc, serialize_to_document};

    #[test]
    fn receiptless_home_debt_requires_the_exact_superseded_dispatch() {
        use crate::store::outbox_debts::DispatchedHome;
        let id = SandboxId("sandbox-original".into());
        let policy = HomeVolumePolicy {
            mode: Default::default(),
            capacity_gib: 1,
            storage_class: "storage".into(),
            template_name: "seed".into(),
            template_generation: "seed-uid".into(),
        };
        let mut home = SandboxHome::reserve(&id, policy).unwrap();
        home.request.scope =
            Some(HomeVolumeScope::from_authority("kubernetes-pvc-v1", &["scope"]).unwrap());
        let lease = ActiveOpLease::successor(
            None,
            "create-original".into(),
            MajorOpKind::ProvisionSandbox,
            "worker".into(),
            0,
        )
        .unwrap();
        let target = DispatchedHome {
            request: home.request.clone(),
            operation_id: lease.op_id.clone(),
            origin_fence: lease.originating_fence(),
            runtime_generation: 1,
        };
        let mut parent = doc! {"status":"provisioning", "op_lease":serialize_to_document(&lease).unwrap(), "runtime_generation":1_i64};
        assert!(dispatched_home(&parent, &home).is_err());
        for marker in [
            target.marker().unwrap(),
            crate::store::sandbox_admission::atomic_create::single_home_dispatch(
                target.marker().unwrap(),
            ),
        ] {
            parent.insert("op_create_home_dispatch", marker);
            let stored = dispatched_home(&parent, &home).unwrap();
            assert_eq!(
                stored,
                HomeReleaseTarget::Dispatched(Box::new(target.clone()))
            );
            assert!(matches!(
                crate::sandbox::native_retire::retirement_home_intent(vec![stored]),
                Some(crate::store::outbox_debts::PendingIntent::HomeReleaseGroup(
                    _
                ))
            ));
        }
        let mut sandbox = crate::store::sandbox_mongo_integration_tests::sandbox(id.as_str());
        sandbox.lifecycle.home = Some(Box::new(home.clone()));
        let mut failed = parent.clone();
        failed.insert("status", "failed");
        let payload = |dispatch| {
            doc! {
                "targets": mongodb::bson::serialize_to_bson(&[
                    HomeReleaseTarget::Dispatched(Box::new(dispatch)),
                ]).unwrap(),
            }
        };
        let unrelated = payload(DispatchedHome {
            operation_id: "create-other".into(),
            ..target.clone()
        });
        let mut historical = HistoricalObligations::default();

        assert!(historical.unpaid_homes(&sandbox, None, &failed).is_err());
        assert_eq!(
            historical.unpaid_homes(&sandbox, None, &parent).unwrap(),
            vec![HomeReleaseTarget::Dispatched(Box::new(target.clone()))],
        );
        historical.homes.push(unrelated);
        assert!(historical.unpaid_homes(&sandbox, None, &failed).is_err());
        assert_eq!(
            historical.unpaid_homes(&sandbox, None, &parent).unwrap(),
            vec![HomeReleaseTarget::Dispatched(Box::new(target.clone()))],
        );
        historical.homes.push(payload(target));
        for _ in 0..2 {
            for row in [&failed, &parent] {
                assert!(historical
                    .unpaid_homes(&sandbox, None, row)
                    .unwrap()
                    .is_empty());
            }
            historical.homes.reverse();
        }

        parent.insert("runtime_generation", 2_i64);
        assert!(dispatched_home(&parent, &home).is_err());
    }
}
