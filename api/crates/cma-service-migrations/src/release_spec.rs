pub use release::{check_release_identity, is_lower_hex, validate_release_bytes};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn lower_hex_byte(byte: u8) -> bool {
    (48 <= byte <= 57) || (97 <= byte <= 102)
}

pub open spec fn is_lower_hex_seq(bytes: Seq<u8>, expected_len: int) -> bool {
    bytes.len() == expected_len
        && forall|index: int|
            0 <= index < bytes.len() ==> lower_hex_byte(#[trigger] bytes[index])
}

pub open spec fn lower_hex_rule(bytes: Seq<u8>, expected_len: int, result: bool) -> bool {
    result == is_lower_hex_seq(bytes, expected_len)
}

pub open spec fn release_identity_rule(
    source: Seq<u8>,
    service_matches: bool,
    digest: Option<&[u8]>,
    result: crate::Result<()>,
) -> bool {
    let digest_valid = match digest {
        Some(value) => is_lower_hex_seq(value@, 64),
        None => false,
    };
    let accepted = is_lower_hex_seq(source, 40) && service_matches && digest_valid;
    result == if accepted {
        Ok(())
    } else {
        Err("migration requires the service's immutable release identity")
    }
}

pub open spec fn digest_delimiter(image: Seq<u8>, at: int) -> bool {
    0 <= at && at + 8 <= image.len()
        && image.subrange(at, at + 8) =~= seq![b'@', b's', b'h', b'a', b'2', b'5', b'6', b':']
}

pub open spec fn first_digest_delimiter(image: Seq<u8>, at: int) -> bool {
    digest_delimiter(image, at) && forall |i: int| 0 <= i < at ==> !#[trigger] digest_delimiter(image, i)
}

pub open spec fn final_repository_segment(image: Seq<u8>, at: int, start: int) -> bool {
    0 <= start <= at <= image.len() && (start == 0 || image[start - 1] == b'/')
        && forall |i: int| start <= i < at ==> #[trigger] image[i] != b'/'
}

pub open spec fn release_bytes_result(source: Seq<u8>, image: Seq<u8>, service: Seq<u8>) -> crate::Result<()> {
    let valid_image = exists |at: int, start: int| #[trigger] first_digest_delimiter(image, at)
        && #[trigger] final_repository_segment(image, at, start)
        && image.subrange(start, at) == service
        && is_lower_hex_seq(image.skip(at + 8), 64);
    if is_lower_hex_seq(source, 40) && valid_image {
        Ok(())
    } else {
        Err("migration requires the service's immutable release identity")
    }
}

pub open spec fn release_validate_rule(release: &Release, service: &str, result: crate::Result<()>) -> bool {
    result == release_bytes_result(release.source.spec_bytes(), release.image.spec_bytes(), service.spec_bytes())
}

pub proof fn lemma_release_parts_unique(image: Seq<u8>, at: int, start: int)
    requires first_digest_delimiter(image, at), final_repository_segment(image, at, start),
    ensures forall |other_at: int, other_start: int| #[trigger] first_digest_delimiter(image, other_at)
        && #[trigger] final_repository_segment(image, other_at, other_start)
        ==> other_at == at && other_start == start,
{
    assert forall |other_at: int, other_start: int| #[trigger] first_digest_delimiter(image, other_at)
        && #[trigger] final_repository_segment(image, other_at, other_start)
        implies other_at == at && other_start == start by {
        if other_at < at {
            assert(!digest_delimiter(image, other_at));
        } else if at < other_at {
            assert(!digest_delimiter(image, at));
        }
        if other_start < start {
            assert(image[start - 1] != b'/');
        } else if start < other_start {
            assert(image[other_start - 1] != b'/');
        }
    };
}

}
