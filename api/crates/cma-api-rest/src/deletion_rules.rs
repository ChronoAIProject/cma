//! Admission and response rules for account and document commands.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deletion_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CommandPartsError<K, B> {
    Key(K),
    Body(B),
}

/// A durable command requires a key before its decoded body can be used.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_parts_rule(key, body, result)))]
pub fn command_parts<K, B, KE, BE>(
    key: Result<K, KE>,
    body: Result<B, BE>,
) -> Result<(K, B), CommandPartsError<KE, BE>> {
    let key = match key {
        Ok(key) => key,
        Err(error) => return Err(CommandPartsError::Key(error)),
    };
    match body {
        Ok(body) => Ok((key, body)),
        Err(error) => Err(CommandPartsError::Body(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeletionRequestError<K, B> {
    OwnerSessionRequired,
    Command(CommandPartsError<K, B>),
}

/// Another authentication method vetoes the account deletion request before
/// the operation key or command body can determine its outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_request_rule(other_auth, key, body, result)))]
pub fn deletion_request_parts<K, B, KE, BE>(
    other_auth: bool,
    key: Result<K, KE>,
    body: Result<B, BE>,
) -> Result<(K, B), DeletionRequestError<KE, BE>> {
    if other_auth {
        return Err(DeletionRequestError::OwnerSessionRequired);
    }
    match command_parts(key, body) {
        Ok(parts) => Ok(parts),
        Err(error) => Err(DeletionRequestError::Command(error)),
    }
}

/// Only the exact acknowledgement spelling consents to irreversible deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_acknowledgement_rule(value, result)))]
pub fn acknowledges_deletion(value: Option<&str>) -> bool {
    match value {
        Some(text) => text == "irreversible",
        None => false,
    }
}

/// Preserve the service outcome and the route's exact success status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_response_rule(value, status, result)))]
pub fn command_response<T, E>(value: Result<T, E>, status: u16) -> Result<(u16, T), E> {
    match value {
        Ok(value) => Ok((status, value)),
        Err(error) => Err(error),
    }
}

/// An optional document share token is a single field of 64 lowercase hex bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_token_rule(first, repeated, result)))]
pub fn document_token_allowed(first: Option<&[u8]>, repeated: bool) -> bool {
    if repeated {
        return false;
    }
    match first {
        Some(value) => crate::lower_hex_bytes(value, 64),
        None => true,
    }
}
