//! Source and connection qualification for retained credential material.

use super::credential_replay::MaterialSource;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_checks_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SourceAuthority<'a> {
    pub provider_id: &'a str,
    pub version: i64,
    pub expiry: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingShape {
    pub valid_id: bool,
    pub endpoint: Option<Option<(usize, bool, bool)>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Default)]
pub struct SourceObservations<'a> {
    pub binding: Option<BindingShape>,
    pub valid_route: Option<bool>,
    pub digest: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceAction<'a> {
    Refuse,
    ReadBindingId(&'a str),
    ReadBindingEndpoint(Option<&'a str>),
    ValidateRoute,
    DigestValue,
    Accept,
}

/// Rule — Check source authority before qualifying a managed route or comparing the observed supplied digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credential_source_result(source, authority, has_route, observed, result),
))]
pub fn credential_source<'a>(
    source: MaterialSource<'a>,
    authority: SourceAuthority<'_>,
    has_route: bool,
    observed: SourceObservations<'_>,
) -> SourceAction<'a> {
    use SourceAction::{
        Accept, DigestValue, ReadBindingEndpoint, ReadBindingId, Refuse, ValidateRoute,
    };

    let expected = match source {
        MaterialSource::Managed | MaterialSource::ManagedConnection { .. } => {
            return if authority.expiry.is_empty() {
                Refuse
            } else if !has_route {
                Accept
            } else {
                match observed.valid_route {
                    None => ValidateRoute,
                    Some(true) => Accept,
                    Some(false) => Refuse,
                }
            };
        }
        MaterialSource::Binding { id, tool_endpoint } => {
            let Some(binding) = observed.binding else {
                return ReadBindingId(id);
            };
            if !binding.valid_id {
                return Refuse;
            }
            let Some(endpoint) = binding.endpoint else {
                return ReadBindingEndpoint(tool_endpoint);
            };
            if let Some((bytes, whitespace, control)) = endpoint {
                if bytes == 0 || bytes > 4096 || whitespace || control {
                    return Refuse;
                }
            }
            None
        }
        MaterialSource::Provided { key_sha256 } => Some(key_sha256.as_bytes()),
    };
    let bytes = authority.provider_id.as_bytes();
    let prefix = [b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-'];
    if !bytes.starts_with(&prefix) {
        return Refuse;
    }
    let provider_digest = &bytes[9..];
    let candidate = match expected {
        Some(source_digest) => source_digest,
        None => provider_digest,
    };
    if candidate.len() != 64 || !candidate.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == digest_byte(*byte)))]
        |byte| byte.is_ascii_digit() || matches!(*byte, b'a'..=b'f'),
    ) || candidate != provider_digest
    {
        return Refuse;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(provider_digest@ == bytes@.skip(9));
        assert(candidate@ == provider_digest@);
        assert(credential_digest_shape(provider_digest@));
        assert(bytes@ == authority.provider_id.spec_bytes());
        assert(prefix@ == seq![112u8, 114u8, 111u8, 118u8, 105u8, 100u8, 101u8, 100u8, 45u8]);
        assert(prefix@.is_prefix_of(bytes@));
    }
    if authority.version != 1 || !authority.expiry.is_empty() || has_route {
        return Refuse;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(supplied_authority_matches(source, authority, has_route, observed));
        if source is Binding {
            assert(observed.binding is Some && observed.binding->0.valid_id);
            assert(observed.binding->0.endpoint is Some);
        }
    }
    let Some(digest) = observed.digest else {
        return DigestValue;
    };
    let digest_bytes = digest.as_bytes();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(observed.digest == Some(digest));
        assert(digest_bytes@ == digest.spec_bytes());
    }
    if digest_bytes == provider_digest {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(digest_bytes@ == provider_digest@);
            assert(digest.spec_bytes() == authority.provider_id.spec_bytes().skip(9));
            assert(observed.digest->0.spec_bytes() == digest.spec_bytes());
            assert(!(source is Managed) && !(source is ManagedConnection));
            assert(!(source is Binding) || observed.binding->0.endpoint is Some);
            assert(supplied_authority_matches(source, authority, has_route, observed));
        }
        return Accept;
    }
    Refuse
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InitialConnection<'a> {
    pub service: &'a str,
    pub id: &'a str,
    pub repository: &'a str,
    pub public_write: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ConnectionInputs<'a> {
    pub github: &'a str,
    pub revised: Option<Option<(&'a str, &'a str)>>,
    pub initial: Option<InitialConnection<'a>>,
    pub route_id: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionAction {
    Refuse,
    ValidateRoute,
    ReadRepository,
    Accept,
}

/// Rule — Qualify the exact selected GitHub route before comparing its optional repository and access requirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    credential_connection_result(input, valid_route, repository, result),
))]
pub fn credential_connection(
    input: ConnectionInputs<'_>,
    valid_route: Option<bool>,
    repository: Option<Option<(&str, bool)>>,
) -> ConnectionAction {
    use ConnectionAction::{Accept, ReadRepository, Refuse, ValidateRoute};

    let selected = match input.revised {
        Some(selection) => selection,
        None => match input.initial {
            Some(initial) => Some((initial.service, initial.id)),
            None => None,
        },
    };
    let (service, id) = match (selected, input.route_id) {
        (None, None) => return Accept,
        (Some((service, id)), Some(actual)) if service == input.github && id == actual => {
            (service, id)
        }
        _ => return Refuse,
    };
    match valid_route {
        None => return ValidateRoute,
        Some(false) => return Refuse,
        Some(true) => {}
    }
    let Some(repository) = repository else {
        return ReadRepository;
    };
    let required = match input.initial {
        Some(initial) if initial.service == service && initial.id == id => {
            Some((initial.repository, initial.public_write))
        }
        _ => None,
    };
    match (required, repository) {
        (None, None) => Accept,
        (Some((required, need)), Some((actual, access)))
            if required == actual && need == access =>
        {
            Accept
        }
        _ => Refuse,
    }
}
