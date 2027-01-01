//! Plain-data rules for the compiled Agent Manager identity.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("build_stamp_decision_spec.rs");

// Git Documentation/technical/hash-function-transition.adoc: SHA-1 object names have 40 hex digits.
// The build identity requires lowercase and excludes the zero revision sentinel.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SHA1_HEX_LENGTH: usize = 40;
// web/src/shell/releaseVersion.ts: the Git version uses the first twelve revision bytes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const GIT_STAMP_HASH_LENGTH: usize = 12;

// Rule — Require a full, lowercase, nonzero Git SHA-1 object name.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures build_sha_rule(sha@, valid)))]
pub fn build_sha_valid(sha: &[u8]) -> bool {
    if sha.len() != SHA1_HEX_LENGTH {
        return false;
    }
    let mut index = 0;
    let mut nonzero = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant sha.len() == 40, index <= sha.len(),
            forall|i: int| 0 <= i < index ==> sha_hex(#[trigger] sha@[i]),
            nonzero == (exists|i: int| 0 <= i < index && #[trigger] sha@[i] != 48),
        decreases sha.len() - index
    ))]
    while index < sha.len() {
        let byte = sha[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        if byte != b'0' {
            nonzero = true;
        }
        index += 1;
    }
    nonzero
}

// Rule — A git build name identifies exactly the first twelve bytes of the SHA.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures build_git_rule(version@, sha@, valid)))]
pub fn build_git_version_valid(version: &[u8], sha: &[u8]) -> bool {
    if version.len() != GIT_STAMP_HASH_LENGTH + 4
        || sha.len() < GIT_STAMP_HASH_LENGTH
        || version[0] != b'g'
        || version[1] != b'i'
        || version[2] != b't'
        || version[3] != b'-'
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant version.len() == 16, sha.len() >= 12, index <= 12,
            version@[0] == 103, version@[1] == 105, version@[2] == 116, version@[3] == 45,
            forall|i: int| 0 <= i < index ==> #[trigger] version@[i + 4] == sha@[i],
        decreases 12 - index
    ))]
    while index < GIT_STAMP_HASH_LENGTH {
        if version[index + 4] != sha[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — The release number has three nonempty ASCII decimal components, optionally prefixed by v.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures release_core_rule(core@, valid)))]
pub fn release_core_valid(core: &[u8]) -> bool {
    let start: usize = if !core.is_empty() && core[0] == b'v' {
        1
    } else {
        0
    };
    let mut index = start;
    let mut dots = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= index <= core.len(),
            start == release_start(core@),
            dots <= 2,
            dots as int == release_dots(core@, start as int, index as int),
            forall|i: int| start <= i < index ==> release_core_byte(core@, start as int, i),
        decreases core.len() - index
    ))]
    while index < core.len() {
        let byte = core[index];
        if byte == b'.' {
            if index == start || core[index - 1] == b'.' {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!release_core_byte(core@, start as int, index as int));
                }
                return false;
            }
            dots += 1;
            if dots > 2 {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    proof fn release_dots_monotone(core: Seq<u8>, start: int, prefix: int, end: int)
                        requires start <= prefix <= end
                        ensures release_dots(core, start, prefix) <= release_dots(core, start, end)
                        decreases end - prefix
                    {
                        if end > prefix {
                            release_dots_monotone(core, start, prefix, end - 1);
                        }
                    }
                    release_dots_monotone(core@, start as int, index as int + 1, core.len() as int);
                }
                return false;
            }
        } else if !byte.is_ascii_digit() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!release_core_byte(core@, start as int, index as int));
            }
            return false;
        }
        index += 1;
    }
    dots == 2 && index > start && core[index - 1] != b'.'
}

// Rule — Release prerelease or metadata components are nonempty ASCII alphanumeric, dots or dashes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures release_suffix_rule(part@, valid)))]
pub fn release_suffix_valid(part: &[u8]) -> bool {
    if part.is_empty() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant part.len() > 0, index <= part.len(),
            forall|i: int| 0 <= i < index ==> release_suffix_byte(#[trigger] part@[i]),
        decreases part.len() - index
    ))]
    while index < part.len() {
        let byte = part[index];
        if !byte.is_ascii_alphanumeric() && !matches!(byte, b'.' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A release version has a valid core and each optional suffix must satisfy the release grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures release_version_rule(core, prerelease, metadata, valid)))]
pub fn release_version_valid(core: bool, prerelease: Option<bool>, metadata: Option<bool>) -> bool {
    core && prerelease != Some(false) && metadata != Some(false)
}

// Rule — Use the first metadata separator, then the first prerelease separator before it.
#[allow(clippy::manual_map, reason = "Verus needs the branches to check the suffix contracts")]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures release_stamp_text_rule(version@, valid)))]
pub fn release_stamp_text_valid(version: &[u8]) -> bool {
    let (release, metadata) = first_release_delimiter(version, b'+');
    let (core, prerelease) = first_release_delimiter(release, b'-');
    let valid_core = release_core_valid(core);
    let valid_pre = match prerelease {
        Some(part) => Some(release_suffix_valid(part)),
        None => None,
    };
    let valid_meta = match metadata {
        Some(part) => Some(release_suffix_valid(part)),
        None => None,
    };
    let valid = release_version_valid(valid_core, valid_pre, valid_meta);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn lemma_release_fields_unique(
            text: Seq<u8>, delimiter: u8, first: Seq<u8>, first_tail: Option<Seq<u8>>,
            second: Seq<u8>, second_tail: Option<Seq<u8>>,
        )
            requires release_fields(text, delimiter, first, first_tail),
                release_fields(text, delimiter, second, second_tail),
            ensures first == second, first_tail == second_tail,
        {
            if first_tail is Some && second_tail is Some {
                if first.len() < second.len() {
                    assert(text[first.len() as int] != delimiter);
                } else if second.len() < first.len() {
                    assert(text[second.len() as int] != delimiter);
                }
            } else if first_tail is Some {
                assert(text.contains(delimiter));
            } else if second_tail is Some {
                assert(text.contains(delimiter));
            }
        }

        let pre = match prerelease { Some(part) => Some(part@), None => None };
        let meta = match metadata { Some(part) => Some(part@), None => None };
        assert(release_fields(version@, 43, release@, meta));
        assert(release_fields(release@, 45, core@, pre));
        if !valid {
            assert forall|number: Seq<u8>, prefix: Seq<u8>, p: Option<Seq<u8>>, m: Option<Seq<u8>>|
                #![trigger release_fields(version@, 43, prefix, m), release_fields(prefix, 45, number, p)]
                release_fields(version@, 43, prefix, m) && release_fields(prefix, 45, number, p)
                implies !(release_core_rule(number, true)
                    && (p is None || release_suffix_rule(p->0, true))
                    && (m is None || release_suffix_rule(m->0, true))) by {
                lemma_release_fields_unique(version@, 43, release@, meta, prefix, m);
                lemma_release_fields_unique(release@, 45, core@, pre, number, p);
            };
        }
    }
    valid
}

// Rule — Return the exact fields before and after the first delimiter byte, or the entire input.
#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures release_delimiter_rule(input@, delimiter, parts)))]
pub fn first_release_delimiter(input: &[u8], delimiter: u8) -> (&[u8], Option<&[u8]>) {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= input.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] input@[i] != delimiter,
        decreases input.len() - index,
    ))]
    while index < input.len() {
        if input[index] == delimiter {
            let (head, rest) = input.split_at(index);
            let (_, suffix) = rest.split_at(1);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(suffix@ =~= input@.skip(index as int + 1));
            }
            return (head, Some(suffix));
        }
        index += 1;
    }
    (input, None)
}

// Rule — A stamp needs a valid source SHA and a release name or the matching Git build name.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures build_stamp_rule(sha, git_version, release_version, valid)))]
pub fn build_stamp_valid(sha: bool, git_version: bool, release_version: bool) -> bool {
    sha && (git_version || release_version)
}

// Rule — Accept a valid revision with either its matching Git name or a release version.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures build_stamp_text_rule(version@, sha@, valid)))]
pub fn build_stamp_text_valid(version: &[u8], sha: &[u8]) -> bool {
    let valid_revision = build_sha_valid(sha);
    let valid_git = valid_revision && build_git_version_valid(version, sha);
    let release = valid_revision && !valid_git && release_stamp_text_valid(version);
    build_stamp_valid(valid_revision, valid_git, release)
}

// RFC 9110 §§15.3.1 and 15.6.4: successful response and service unavailable.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_OK: u16 = 200;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_SERVICE_UNAVAILABLE: u16 = 503;

// Rule — Only a valid build stamp returns success; an unavailable build stamp returns HTTP 503.
#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures build_http_status_rule(stamped, status)))]
pub fn build_http_status(stamped: bool) -> u16 {
    if stamped {
        HTTP_OK
    } else {
        HTTP_SERVICE_UNAVAILABLE
    }
}
