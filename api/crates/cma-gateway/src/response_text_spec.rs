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

}
