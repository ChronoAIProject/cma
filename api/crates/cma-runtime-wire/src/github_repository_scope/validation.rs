#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ManagementUrl<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

// Rule — Require the exact connection path and a credential-free HTTPS URL with a host.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == management_url_fields_rule(url, connection)))]
pub fn management_url_fields_valid(url: ManagementUrl<'_>, connection: &str) -> bool {
    if url.scheme != "https"
        || url.host.is_none()
        || url.username != ""
        || url.password.is_some()
        || url.query.is_some()
        || url.fragment.is_some()
    {
        return false;
    }
    let mut expected = "/keys/".to_owned();
    expected.push_str(connection);
    url.path == expected.as_str()
}

// Rule — Require two canonical nonempty repository components joined by one slash.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == repository_slug_rule(repo.spec_bytes())))]
pub fn repository_slug_valid(repo: &str) -> bool {
    let bytes = repo.as_bytes();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == repo.spec_bytes(),
            forall |i: int| 0 <= i < index ==> #[trigger] bytes@[i] != b'/',
    ))]
    for index in 0..bytes.len() {
        if bytes[index] == b'/' {
            let valid =
                valid_slug_component(&bytes[..index]) && valid_slug_component(&bytes[index + 1..]);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(bytes@.take(index as int) =~= bytes@.subrange(0, index as int));
                assert(bytes@.skip(index + 1) =~= bytes@.subrange(index + 1, bytes@.len() as int));
                assert forall |i: int| 0 <= i < bytes@.len() && #[trigger] bytes@[i] == b'/'
                    && repository_component_rule(bytes@.take(i)) implies i == index by {
                    if i > index {
                        assert(bytes@.take(i)[index as int] == b'/');
                    }
                }
                assert(valid ==> repository_slug_rule(bytes@));
                assert(!valid ==> !repository_slug_rule(bytes@));
            }
            return valid;
        }
    }
    false
}

// Rule — Accept at most 100 ASCII selector bytes, excluding empty and dot components.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == repository_component_rule(bytes@)))]
pub fn valid_slug_component(bytes: &[u8]) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if bytes@.len() == 1 && bytes@[0] == b'.' {
            assert(bytes@ =~= seq![b'.']);
        }
        if bytes@.len() == 2 && bytes@[0] == b'.' && bytes@[1] == b'.' {
            assert(bytes@ =~= seq![b'.', b'.']);
        }
    }
    !bytes.is_empty() && bytes.len() <= 100
        && !(bytes.len() == 1 && bytes[0] == b'.')
        && !(bytes.len() == 2 && bytes[0] == b'.' && bytes[1] == b'.')
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == repository_component_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'.' | b'_' | b'-'),
        )
}
