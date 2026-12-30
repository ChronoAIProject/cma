#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::lower_hex_rule(bytes@, expected_len as int, result)))]
pub fn is_lower_hex(bytes: &[u8], expected_len: usize) -> bool {
    bytes.len() == expected_len
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == super::lower_hex_byte(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::release_identity_rule(source@, service_matches, digest, result)))]
pub fn check_release_identity(
    source: &[u8],
    service_matches: bool,
    digest: Option<&[u8]>,
) -> crate::Result<()> {
    if is_lower_hex(source, 40)
        && service_matches
        && match digest {
            Some(value) => is_lower_hex(value, 64),
            None => false,
        }
    {
        Ok(())
    } else {
        Err("migration requires the service's immutable release identity")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == super::release_bytes_result(source@, image@, service@)))]
pub fn validate_release_bytes(source: &[u8], image: &[u8], service: &[u8]) -> crate::Result<()> {
    let mut at = 0;
    let mut segment = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            segment <= at <= image.len(),
            super::final_repository_segment(image@, at as int, segment as int),
            forall |i: int| 0 <= i < at ==> !super::digest_delimiter(image@, i),
        decreases image.len() - at
    ))]
    while at < image.len() {
        if image.len() - at >= 8
            && image[at] == b'@'
            && image[at + 1] == b's'
            && image[at + 2] == b'h'
            && image[at + 3] == b'a'
            && image[at + 4] == b'2'
            && image[at + 5] == b'5'
            && image[at + 6] == b'6'
            && image[at + 7] == b':'
        {
            let repository = &image[segment..at];
            let digest = &image[at + 8..image.len()];
            let service_matches = repository.len() == service.len() && {
                let mut index = 0;
                #[cfg_attr(verus_keep_ghost, verus_spec(
                    invariant
                        index <= repository.len() == service.len(),
                        forall |i: int| 0 <= i < index ==> #[trigger] repository@[i] == service@[i],
                    decreases repository.len() - index
                ))]
                while index < repository.len() && repository[index] == service[index] {
                    index += 1;
                }
                index == repository.len()
            };
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(super::digest_delimiter(image@, at as int));
                assert(super::first_digest_delimiter(image@, at as int));
                super::lemma_release_parts_unique(image@, at as int, segment as int);
                assert(repository@ =~= image@.subrange(segment as int, at as int));
                assert(digest@ =~= image@.skip(at as int + 8));
                assert(service_matches == (repository@ =~= service@));
                assert((service_matches && super::is_lower_hex_seq(digest@, 64)) == (exists |delimiter: int, start: int|
                    #[trigger] super::first_digest_delimiter(image@, delimiter)
                    && #[trigger] super::final_repository_segment(image@, delimiter, start)
                    && image@.subrange(start, delimiter) == service@
                    && super::is_lower_hex_seq(image@.skip(delimiter + 8), 64)));
            }
            return check_release_identity(source, service_matches, Some(digest));
        }
        if image[at] == b'/' {
            segment = at + 1;
        }
        at += 1;
    }
    check_release_identity(source, false, None)
}
