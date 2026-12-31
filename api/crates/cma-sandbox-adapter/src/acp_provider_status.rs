//! Read only the bounded ASCII transport status before the diagnostic body.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_provider_status_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures provider_status_rule(bytes@, value)))]
pub fn provider_status(bytes: &[u8]) -> Option<u16> {
    let limit = bytes.len().min(128);
    // ASCII "unexpected status ", including the trailing space.
    let prefix: &[u8] = &[
        b'u', b'n', b'e', b'x', b'p', b'e', b'c', b't', b'e', b'd', b' ',
        b's', b't', b'a', b't', b'u', b's', b' ',
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(prefix@ =~= status_prefix());
        assert(prefix@.len() == 18);
        assert(!status_whitespace(prefix@[0]));
    }

    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            limit == status_scan_length(bytes@),
            limit <= bytes.len(),
            start <= limit,
            start <= 9,
            forall |i: int| 0 <= i < start ==> status_whitespace(#[trigger] bytes@[i]),
        decreases 9 - start,
    ))]
    while start < limit && start < 9 && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |candidate: int| #[trigger] status_at(bytes@, candidate)
            implies start <= candidate by {
            if candidate < start {
                assert(status_whitespace(bytes@[candidate]));
                assert(!status_whitespace(bytes@[candidate]));
            }
        }
    }
    if start == 9 || limit - start < prefix.len() + 4 {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |candidate: int| #[trigger] status_at(bytes@, candidate) implies false by {
                assert(start <= candidate);
                assert(candidate < 9);
                assert(candidate + prefix.len() + 4 <= limit);
            }
        }
        return None;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(!status_whitespace(bytes@[start as int]));
        assert forall |candidate: int| #[trigger] status_at(bytes@, candidate)
            implies candidate == start by {
            if start < candidate {
                assert(status_whitespace(bytes@[start as int]));
            }
        }
    }

    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            limit == status_scan_length(bytes@),
            limit <= bytes.len(),
            start < 9,
            prefix@ =~= status_prefix(),
            prefix.len() == 18,
            offset <= prefix.len(),
            start + prefix.len() + 4 <= limit,
            forall |i: int| 0 <= i < start ==> status_whitespace(#[trigger] bytes@[i]),
            !status_whitespace(bytes@[start as int]),
            forall |candidate: int| #[trigger] status_at(bytes@, candidate) ==> candidate == start,
            forall |i: int| 0 <= i < offset ==> #[trigger] bytes@[start + i] == prefix@[i],
        decreases prefix.len() - offset,
    ))]
    while offset < prefix.len() {
        if bytes[start + offset] != prefix[offset] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall |candidate: int| #[trigger] status_at(bytes@, candidate) implies false by {
                    assert(candidate == start);
                    assert(bytes@.subrange(start as int, start + prefix.len())[offset as int] == prefix@[offset as int]);
                    assert(bytes@.subrange(start as int, start + prefix.len())[offset as int] == bytes@[start + offset]);
                }
            }
            return None;
        }
        offset += 1;
    }

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let observed = bytes@.subrange(start as int, start + prefix.len());
        assert forall |i: int| 0 <= i < prefix.len() implies #[trigger] observed[i] == prefix@[i] by {
            assert(bytes@[start + i] == prefix@[i]);
        }
        assert(observed =~= prefix@);
        assert(status_start(bytes@, start as int));
    }

    let hundreds = start + prefix.len();
    let separator = hundreds + 3;
    let first = bytes[hundreds];
    let second = bytes[hundreds + 1];
    let third = bytes[hundreds + 2];
    if !first.is_ascii_digit() || !second.is_ascii_digit() || !third.is_ascii_digit() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |candidate: int| #[trigger] status_at(bytes@, candidate) implies false by {
                assert(candidate == start);
                assert(status_code_digits(bytes@, hundreds as int));
            }
        }
        return None;
    }

    match bytes[separator] {
        b':' => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(status_separator(bytes@, separator as int));
            }
        }
        b' ' => {
            let reason = separator + 1;
            if reason == limit || !bytes[reason].is_ascii_alphabetic() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert forall |candidate: int| #[trigger] status_at(bytes@, candidate) implies false by {
                        assert(candidate == start);
                        assert(status_separator(bytes@, separator as int));
                    }
                }
                return None;
            }
            let mut end = reason + 1;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant
                    limit == status_scan_length(bytes@),
                    limit <= bytes.len(),
                    status_start(bytes@, start as int),
                    forall |candidate: int| #[trigger] status_at(bytes@, candidate) ==> candidate == start,
                    status_code_digits(bytes@, hundreds as int),
                    separator == hundreds + 3,
                    hundreds == start + status_prefix().len(),
                    bytes@[separator as int] == b' ',
                    reason == separator + 1,
                    reason < end <= limit,
                    status_letter(bytes@[reason as int]),
                    forall |i: int| reason < i < end ==> status_reason_byte(#[trigger] bytes@[i]),
                decreases limit - end,
            ))]
            while end < limit && bytes[end] != b':' {
                let byte = bytes[end];
                if !byte.is_ascii_alphabetic() && !matches!(byte, b' ' | b'-') {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert forall |candidate: int| #[trigger] status_at(bytes@, candidate) implies false by {
                            assert(candidate == start);
                            assert(status_separator(bytes@, separator as int));
                            let terminator = choose |i: int| status_reason_end(bytes@, separator as int, i);
                            if terminator < end {
                                assert(status_reason_byte(bytes@[terminator]));
                            } else if terminator > end {
                                assert(status_reason_byte(bytes@[end as int]));
                            }
                        }
                    }
                    return None;
                }
                end += 1;
            }
            if end == limit {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert forall |candidate: int| #[trigger] status_at(bytes@, candidate) implies false by {
                        assert(candidate == start);
                        assert(status_separator(bytes@, separator as int));
                        let terminator = choose |i: int| status_reason_end(bytes@, separator as int, i);
                        assert(status_reason_byte(bytes@[terminator]));
                    }
                }
                return None;
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(status_reason_end(bytes@, separator as int, end as int));
                assert(status_separator(bytes@, separator as int));
            }
        }
        _ => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall |candidate: int| #[trigger] status_at(bytes@, candidate) implies false by {
                    assert(candidate == start);
                    assert(status_separator(bytes@, separator as int));
                }
            }
            return None;
        }
    }

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(status_at(bytes@, start as int));
    }

    Some(u16::from(first - b'0') * 100 + u16::from(second - b'0') * 10 + u16::from(third - b'0'))
}
