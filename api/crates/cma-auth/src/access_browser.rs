//! Eligibility for cookie reads that can omit the provider profile.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_browser_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BrowserClaims<'a> {
    Unreadable,
    Parsed {
        token_type: Option<&'a str>,
        client: Option<&'a str>,
        no_confirmation: bool,
        no_key: bool,
        no_forwarding: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserStep {
    CheckPersonal,
    ReadClaims,
    Ordinary,
    Profile,
}

// Rule — Only personal access for the provider client without confirmation, key or forwarding evidence can omit a profile read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_step_rule(provider, personal, claims, result)))]
pub fn browser_step(
    provider: Option<&str>,
    personal: Option<bool>,
    claims: Option<BrowserClaims<'_>>,
) -> BrowserStep {
    use BrowserStep::*;
    match (provider, personal, claims) {
        (None, _, _) | (_, Some(false), _) => Profile,
        (_, None, _) => CheckPersonal,
        (_, _, None) => ReadClaims,
        (
            Some(expected),
            _,
            Some(BrowserClaims::Parsed {
                token_type: Some(kind),
                client: Some(client),
                no_confirmation: true,
                no_key: true,
                no_forwarding: true,
            }),
        ) if kind == "access" && client == expected => Ordinary,
        _ => Profile,
    }
}
