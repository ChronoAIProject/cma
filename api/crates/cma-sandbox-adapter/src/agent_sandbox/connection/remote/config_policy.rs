#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("config_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RemoteOriginFields<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

// Rule — Only an explicit Google metadata configuration selects metadata authentication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures remote_authentication_rule(metadata, result)))]
pub fn remote_uses_metadata(metadata: Option<bool>) -> bool {
    metadata == Some(true)
}

// Rule — Admit only a bounded HTTPS origin with a host and no credentials, path suffix, query or fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures remote_origin_fields_rule(length, fields, result)))]
pub fn remote_origin_fields_allowed(length: usize, fields: RemoteOriginFields<'_>) -> bool {
    length <= 2_048
        && fields.scheme == "https"
        && fields.host.is_some()
        && fields.username.is_empty()
        && fields.password.is_none()
        && fields.path == "/"
        && fields.query.is_none()
        && fields.fragment.is_none()
}

// Rule — Match the entered origin exactly to the canonical rendering of the parsed URL.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures remote_canonical_origin_rule(entered, canonical, result)))]
pub fn remote_canonical_origin(entered: &str, canonical: &str) -> bool {
    entered == canonical
}

// Rule — Keep credential path text within 4,096 bytes and reject UTF-8 Unicode C0 and C1 controls.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures remote_credential_text_rule(path@, result)))]
pub fn remote_credential_text_allowed(path: &[u8]) -> bool {
    if path.len() > 4_096 {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= path.len(),
            path.len() <= 4_096,
            forall |i: int| 0 <= i < index ==>
                !remote_credential_control(path@, i, #[trigger] path@[i]),
        decreases path.len() - index,
    ))]
    while index < path.len() {
        let byte = path[index];
        // Unicode 17.0 UnicodeData.txt defines Cc at U+0000..001F and U+007F..009F.
        // In UTF-8, the non-ASCII part of the latter range is C2 followed by 80..9F.
        let control = byte <= 0x1f
            || byte == 0x7f
            || (byte == 0xc2 && index + 1 < path.len() && 0x80 <= path[index + 1]
                && path[index + 1] <= 0x9f);
        if control {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < path@.len()
                    && remote_credential_control(path@, i, #[trigger] path@[i])) by {
                    assert(0 <= (index as int) < path@.len());
                    assert(remote_credential_control(path@, index as int, path@[index as int]));
                };
            }
            return false;
        }
        index += 1;
    }
    true
}
