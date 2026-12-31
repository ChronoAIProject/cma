//! BSON projections for the original native and historical Outbox decoders.

use std::collections::{btree_map::Entry, BTreeMap};

use bson::{Bson, Document};
use cma_types::CompensationDebtKind;
use serde::de::DeserializeOwned;

use crate::outbox_row_state_rules::{
    debt_has_payable_targets, debt_target_collision, debt_targets_envelope,
    historical_debt_payload_route, historical_issuance_flag, historical_key_array,
    historical_mint_present, native_debt_payload_route, DebtTargetCollision,
    HistoricalDebtPayloadRoute, HistoricalKeyArray, NativeDebtPayloadRoute,
};

// formal: blocked — Decode through BSON after debt_targets_envelope qualifies the original fields. | outbox_row_state::original_outbox_decoder_routes
pub fn decode_row_targets<T: DeserializeOwned>(payload: &Document) -> Option<Vec<T>> {
    if !debt_targets_envelope(payload.len(), payload.contains_key("targets")) {
        return None;
    }
    bson::deserialize_from_bson(payload.get("targets")?.clone()).ok()
}

// formal: blocked — Project the BSON observations for native_debt_payload_route. | outbox_row_state::original_outbox_decoder_routes
pub fn observe_native_payload(
    kind: CompensationDebtKind,
    payload: &Document,
) -> NativeDebtPayloadRoute {
    native_debt_payload_route(
        kind,
        payload.len(),
        payload.contains_key("mint_op_id"),
        payload.contains_key("reservation"),
        payload.contains_key("targets"),
    )
}

// formal: blocked — Observe BSON membership before historical_mint_present requires complete evidence. | outbox_row_state::original_outbox_decoder_routes
pub fn observe_historical_mint(payload: &Document) -> bool {
    historical_mint_present(
        payload.contains_key("mint_op_id"),
        payload.contains_key("provider_identity"),
        payload.contains_key("request_digest"),
    )
}

// formal: core — Pass the stored kind through unchanged. | outbox_row_state_rules::historical_debt_payload_route
pub fn observe_historical_payload(kind: CompensationDebtKind) -> HistoricalDebtPayloadRoute {
    historical_debt_payload_route(kind)
}

pub enum HistoricalKeyIds<'a> {
    Empty,
    Decode(&'a [Bson]),
    Invalid,
}

// formal: blocked — Observe BSON field shape and pass it to historical_key_array. | outbox_row_state::original_outbox_decoder_routes
pub fn observe_historical_key_ids(payload: &Document) -> HistoricalKeyIds<'_> {
    let keys = payload.get("legacy_provider_key_ids");
    match (
        historical_key_array(keys.map(|value| matches!(value, Bson::Array(_)))),
        keys,
    ) {
        (HistoricalKeyArray::Empty, _) => HistoricalKeyIds::Empty,
        (HistoricalKeyArray::Decode, Some(Bson::Array(values))) => HistoricalKeyIds::Decode(values),
        _ => HistoricalKeyIds::Invalid,
    }
}

// formal: blocked — Preserve the original BSON issuance flag for historical_issuance_flag. | outbox_row_state::original_outbox_decoder_routes
pub fn observe_historical_issuance(payload: &Document) -> Option<bool> {
    let observed = match payload.get("legacy_unobserved") {
        None => Ok(None),
        Some(Bson::Boolean(value)) => Ok(Some(*value)),
        _ => Err(()),
    };
    historical_issuance_flag(observed).ok()
}

pub enum NormalizedDebtTargetsError<E> {
    Identity(E),
    Conflict,
    Empty,
}

// formal: blocked — Apply the existing BTreeMap key ordering and exact typed equality to debt_target_collision. | outbox_row_state::outbox_targets_keep_sorted_identity_and_first_refusal
pub fn normalize_debt_targets<T: Eq, K: Ord, E>(
    targets: Vec<T>,
    identity: impl Fn(&T) -> Result<K, E>,
) -> Result<Vec<T>, NormalizedDebtTargetsError<E>> {
    let mut unique = BTreeMap::new();
    for target in targets {
        let key = identity(&target).map_err(NormalizedDebtTargetsError::Identity)?;
        match unique.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(target);
            }
            Entry::Occupied(entry) => {
                if debt_target_collision(Some(entry.get() == &target))
                    == DebtTargetCollision::Conflict
                {
                    return Err(NormalizedDebtTargetsError::Conflict);
                }
            }
        }
    }
    if !debt_has_payable_targets(unique.len()) {
        return Err(NormalizedDebtTargetsError::Empty);
    }
    Ok(unique.into_values().collect())
}

// formal: blocked — Keep the original null and absent BSON fields, then call the proved lowercase digest rule. | outbox_row_state::original_outbox_decoder_routes
pub fn observe_source_guard(payload: &Document) -> Option<Option<&str>> {
    match payload.get("source_guard") {
        None | Some(Bson::Null) => Some(None),
        Some(Bson::String(key)) if cma_types::resource_access::digest_valid(key) => Some(Some(key)),
        _ => None,
    }
}
