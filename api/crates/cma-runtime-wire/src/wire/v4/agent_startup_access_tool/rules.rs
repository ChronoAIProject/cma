#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_access_rules_spec.rs");

use super::StartupAccessToolRefusal;

/// Parsed URL fields used to admit the startup consent tool.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParsedStartupEndpoint<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
    pub path: &'a str,
}

// Rule — Require the HTTPS agent-tools route and the exact lowercase capability grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_access_admission(endpoint_width, parsed, capability@, result)))]
pub fn check_startup_access(
    endpoint_width: usize,
    parsed: Option<ParsedStartupEndpoint<'_>>,
    capability: &[u8],
) -> Result<(), StartupAccessToolRefusal> {
    let Some(parsed) = parsed else {
        return Err(StartupAccessToolRefusal);
    };
    if endpoint_width > 2048
        || parsed.scheme != "https"
        || parsed.host.is_none()
        || !parsed.username.is_empty()
        || parsed.password.is_some()
        || parsed.query.is_some()
        || parsed.fragment.is_some()
        || parsed.path != "/api/v1/agent-tools"
    {
        return Err(StartupAccessToolRefusal);
    }
    let prefix = [b'c', b'm', b'a', b'_', b'a', b't', b'_'];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(prefix@ =~= startup_capability_prefix()); }
    if capability.len() != prefix.len() + 64 {
        return Err(StartupAccessToolRefusal);
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant capability@.len() == 71,
            prefix@ == startup_capability_prefix(),
            forall |i: int| 0 <= i < index ==> #[trigger] capability@[i] == prefix@[i],
    ))]
    for index in 0..prefix.len() {
        if capability[index] != prefix[index] {
            return Err(StartupAccessToolRefusal);
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(capability@.take(7) =~= prefix@); }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant capability@.len() == 71,
            capability@.take(7) =~= startup_capability_prefix(),
            forall |i: int| 7 <= i < index ==> startup_capability_digit(#[trigger] capability@[i]),
    ))]
    for index in prefix.len()..capability.len() {
        let byte = capability[index];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            return Err(StartupAccessToolRefusal);
        }
    }
    Ok(())
}
