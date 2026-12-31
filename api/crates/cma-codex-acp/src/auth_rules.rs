//! Credential acceptance and account status at the ACP protocol boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("auth_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialMode {
    Warm,
    Subscription,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures credential_mode_rule(mode, force_refresh, previous, token, account, result),
))]
pub fn credential_mode(
    mode: Option<&str>,
    force_refresh: bool,
    previous: Option<&str>,
    token: Option<&str>,
    account: Option<&str>,
) -> CredentialMode {
    if matches!(mode, Some(kind) if kind == "warm") && !force_refresh && previous.is_none() {
        CredentialMode::Warm
    } else if matches!(mode, Some(kind) if kind == "subscription")
        && matches!(token, Some(value) if !value.is_empty())
        && matches!(account, Some(id) if !id.is_empty()
            && !matches!(previous, Some(prior) if id != prior))
    {
        CredentialMode::Subscription
    } else {
        CredentialMode::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_outcome_rule(success, message, result)))]
pub fn login_outcome(success: Option<bool>, message: Option<&str>) -> Result<(), &str> {
    if matches!(success, Some(true)) {
        Ok(())
    } else {
        Err(message.unwrap_or("Authentication failed"))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_declined_rule(action, result)))]
pub fn login_declined(action: Option<&str>) -> bool {
    matches!(action, Some(name) if name == "decline")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountStatus {
    Unauthenticated,
    ChatGpt,
    ApiKey,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_status_rule(kind, result)))]
pub fn account_status(kind: Option<&str>) -> AccountStatus {
    let Some(kind) = kind else {
        return AccountStatus::Unauthenticated;
    };
    if kind == "chatgpt" {
        AccountStatus::ChatGpt
    } else if kind == "apiKey" {
        AccountStatus::ApiKey
    } else {
        AccountStatus::Unauthenticated
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fetch_account_rule(fetched, result)))]
pub fn should_fetch_account(fetched: bool) -> bool {
    !fetched
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures select_login_field_rule(first, second, third, result)))]
pub fn select_login_field<T>(first: Option<T>, second: Option<T>, third: Option<T>) -> Option<T> {
    match first {
        Some(value) => Some(value),
        None => match second {
            Some(value) => Some(value),
            None => third,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginMethod {
    DeviceCode,
    ChatGpt,
    Missing,
    Unsupported,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_method_rule(method, result)))]
pub fn login_method(method: Option<&[u8]>) -> LoginMethod {
    let Some(method) = method else {
        return LoginMethod::Missing;
    };
    // Verus exposes explicit array elements to the proof.
    #[allow(clippy::byte_char_slices)]
    let device_pattern = [b'd', b'e', b'v', b'i', b'c', b'e'];
    #[allow(clippy::byte_char_slices)]
    let chatgpt_pattern = [b'c', b'h', b'a', b't', b'g', b'p', b't'];
    let device = &device_pattern;
    let chatgpt = &chatgpt_pattern;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(device@ =~= seq![b'd', b'e', b'v', b'i', b'c', b'e']);
        assert(chatgpt@ =~= seq![b'c', b'h', b'a', b't', b'g', b'p', b't']);
    }
    if has_method_segment(method, device) {
        LoginMethod::DeviceCode
    } else if has_method_segment(method, chatgpt) {
        LoginMethod::ChatGpt
    } else {
        LoginMethod::Unsupported
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_segment_search_rule(text@, segment@, result)))]
pub fn has_method_segment(text: &[u8], segment: &[u8]) -> bool {
    if segment.len() > text.len() {
        return false;
    }
    if segment.is_empty() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(segment_at(text@, segment@, 0)); }
        return true;
    }
    let last = text.len() - segment.len();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= last + 1, last + segment.len() == text.len(), segment.len() > 0,
            forall |start: int| 0 <= start < index ==> !(#[trigger] segment_at(text@, segment@, start)),
        decreases last + 1 - index,
    ))]
    while index <= last {
        if matches_method_segment(text, segment, index) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(segment_at(text@, segment@, index as int)); }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_segment_start_rule(text@, segment@, start as int, result),
))]
pub fn matches_method_segment(text: &[u8], segment: &[u8], start: usize) -> bool {
    if start > text.len() || segment.len() > text.len() - start {
        return false;
    }
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant offset <= segment.len(), start + segment.len() <= text.len(),
            forall |i: int| 0 <= i < offset ==> #[trigger] segment@[i] == text@[start + i],
        decreases segment.len() - offset,
    ))]
    while offset < segment.len() {
        if text[start + offset] != segment[offset] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(text@.subrange(start as int, start + segment@.len())[offset as int]
                    != segment@[offset as int]);
            }
            return false;
        }
        offset += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let candidate = text@.subrange(start as int, start + segment@.len());
        assert(candidate =~= segment@) by {
            assert forall |i: int| 0 <= i < segment@.len() implies
                #[trigger] candidate[i] == segment@[i] by {
                assert(candidate[i] == text@[start + i]);
            };
        };
    }
    true
}
