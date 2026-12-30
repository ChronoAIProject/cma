use vstd::prelude::proof;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{
    encode_utf8, encode_utf8_valid_utf8, is_char_boundary_iff_not_is_continuation_byte,
    is_char_boundary_start_end_of_seq,
};

verus! {

pub open spec fn reply_tag_rule(observed: Option<&str>, required: &str) -> bool {
    match observed {
        Some(tag) => tag@ == required@,
        None => false,
    }
}

pub open spec fn reply_character_boundary(bytes: Seq<u8>, index: int) -> bool {
    index == 0 || index == bytes.len() || (0 < index < bytes.len() && !(128 <= bytes[index] < 192))
}

pub open spec fn reply_prefix_rule(bytes: Seq<u8>, result: Option<usize>) -> bool {
    match result {
        None => bytes.len() == 0,
        Some(end) => {
            &&& bytes.len() > 0
            &&& end <= 32_768 && end <= bytes.len()
            &&& reply_character_boundary(bytes, end as int)
            &&& forall |index: int| end < index <= 32_768 && index <= bytes.len()
                ==> !reply_character_boundary(bytes, index)
        },
    }
}

pub open spec fn rendered_reply_rule(input: &str, rendered: String) -> bool {
    let source = input.spec_bytes();
    let prefix = encode_utf8(rendered@);
    if source.len() == 0 {
        rendered@ == "You are signed in. I couldn't finish the follow-up request; please send another message to continue."@
    } else {
        &&& prefix.len() <= 32_768
        &&& prefix.len() <= source.len()
        &&& prefix == source.take(prefix.len() as int)
        &&& reply_character_boundary(source, prefix.len() as int)
        &&& forall |index: int| prefix.len() < index <= 32_768 && index <= source.len()
            ==> !reply_character_boundary(source, index)
    }
}

}
