use super::child_error;
use crate::sandbox::native_retire::{
    original_home_targets, original_native_runtime_id, retirement_home_payload_covers,
};
use crate::store::outbox_debts::{
    decode_migrated_credential, CredentialTarget, DebtPayload, HomeReleaseTarget,
};
use crate::store::sandbox_transactions::ApplyError;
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

    pub(in crate::store::native_retirement_action) fn unpaid_homes(
        &self,
        sandbox: &Sandbox,
        detached: Option<&SandboxHome>,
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
            let targets = original_home_targets(home).map_err(child_error)?;
            if targets.is_empty() && !prior_home {
                return Err(invalid());
            }
            for target in targets {
                if let HomeReleaseTarget::Reservation(cleanup) = &target {
                    covered_provision |= provision.is_some_and(|reservation| {
                        reservation.generation == cleanup.request.runtime_generation
                            && operation_id == Some(&reservation.operation_id)
                    });
                }
                if !prior_home
                    && !self
                        .homes
                        .iter()
                        .any(|payload| retirement_home_payload_covers(payload, &target))
                    && !unpaid.contains(&target)
                {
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
