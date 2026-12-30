use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub use image_digest::{
    contains_image_field, digest_entry, digest_suffix_start, field_matches, image_digest_entry_rule,
    image_field, same_bytes, FieldMatch,
};

pub open spec fn valid_image_digests_rule(images: Seq<u8>) -> bool {
    forall |start: int, end: int| #[trigger] image_digest::image_field(images, start, end)
        ==> image_digest::image_digest_entry_rule(images.subrange(start, end))
}

pub open spec fn image_qualification_rule(images: Seq<u8>, observed: Seq<u8>) -> bool {
    exists |start: int, end: int, suffix: int|
        #![trigger image_digest::image_field(images, start, end), image_digest::image_digest_suffix_start(observed, suffix)]
        image_digest::image_field(images, start, end)
        && image_digest::image_digest_suffix_start(observed, suffix)
        && images.subrange(start, end) == observed.subrange(suffix, observed.len() as int)
}

}
