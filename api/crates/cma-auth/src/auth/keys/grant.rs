//! Validate the exact issued grant and persist its authority fingerprint.
use super::*;
use crate::bot_key_rules::{
    issued_grant_ids_match, issued_grant_is_bounded, issued_key_metadata,
    provider_grant_digest_fields, provider_grant_id_unseen, provider_grant_identifier,
};

// Also applies bot_key_rules::provider_grant_id_unseen.
// formal: core — Normalize with Rust Unicode trimming and order only IDs admitted by the character and duplicate rules. | bot_key_rules::provider_grant_identifier
fn normalized_identifiers(values: &[String]) -> Option<Vec<&str>> {
    let mut normalized = Vec::with_capacity(values.len());
    for value in values {
        let value = value.trim();
        if !provider_grant_identifier(value.as_bytes())
            || !provider_grant_id_unseen(value, &normalized)
        {
            return None;
        }
        normalized.push(value);
    }
    normalized.sort_unstable();
    Some(normalized)
}

// Also applies bot_key_rules::provider_grant_identifier, bot_key_rules::provider_grant_id_unseen.
// formal: core — Encode the ordered grant fields and hash the existing length-prefixed representation. | bot_key_rules::provider_grant_digest_fields
fn provider_grant_fingerprint(response: &MintedKeyResponse) -> Option<String> {
    let services = normalized_identifiers(&response.allowed_service_ids)?;
    let nodes = normalized_identifiers(&response.allowed_node_ids)?;
    let fields = provider_grant_digest_fields(
        response.scopes.trim(),
        &services,
        &nodes,
        response.allow_all_services,
        response.allow_all_nodes,
    );
    let mut digest = Sha256::new();
    digest.update(b"cma-nyxid-resource-key-grant-v1\0");
    digest.update((fields.scopes.len() as u64).to_be_bytes());
    digest.update(fields.scopes.as_bytes());
    for collection in fields.id_lists {
        digest.update((collection.len() as u64).to_be_bytes());
        for value in collection {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
    }
    digest.update(fields.flags);
    Some(format!("{:x}", digest.finalize()))
}

// Also applies bot_key_rules::issued_grant_ids_match, bot_key_rules::issued_grant_is_bounded.
// formal: core — Construct the original key only after exact provider metadata, grant IDs and bound checks. | bot_key_rules::issued_key_metadata
pub(super) fn minted_key_from_response(
    response: MintedKeyResponse,
    expected_service_ids: &[String],
    expected_node_ids: &[String],
    expires_at: SystemTime,
) -> Option<MintedKey> {
    let expected = normalized_identifiers(expected_service_ids)?;
    let returned = normalized_identifiers(&response.allowed_service_ids)?;
    if !issued_key_metadata(
        &response.id,
        &response.full_key,
        &response.scopes,
        response.state_version,
    ) || !issued_grant_ids_match(Some(&expected), Some(&returned))
        || !issued_grant_ids_match(
            Some(&normalized_identifiers(&response.allowed_node_ids)?),
            Some(&normalized_identifiers(expected_node_ids)?),
        )
        || !issued_grant_is_bounded(
            response.allow_all_services,
            response.allow_all_nodes,
            response.allow_auto_connected_services,
        )
    {
        return None;
    }
    let grant_fingerprint = provider_grant_fingerprint(&response)?;
    Some(MintedKey {
        id: response.id,
        value: SecretValue::new(response.full_key),
        expires_at,
        state_version: response.state_version,
        grant_fingerprint,
        allowed_service_ids: response.allowed_service_ids,
        allowed_node_ids: response.allowed_node_ids,
    })
}

impl MintedKey {
    // Also applies bot_key_rules::provider_grant_identifier, bot_key_rules::provider_grant_id_unseen.
    // formal: core — Compare the exact normalized stored service and node grants in order. | bot_key_rules::issued_grant_ids_match
    pub fn matches_grant(&self, services: &[String], nodes: &[String]) -> bool {
        let Some(observed_services) = normalized_identifiers(services) else {
            return false;
        };
        issued_grant_ids_match(
            Some(&observed_services),
            normalized_identifiers(&self.allowed_service_ids).as_deref(),
        ) && normalized_identifiers(nodes).is_some_and(|observed_nodes| {
            issued_grant_ids_match(
                Some(&observed_nodes),
                normalized_identifiers(&self.allowed_node_ids).as_deref(),
            )
        })
    }
}
