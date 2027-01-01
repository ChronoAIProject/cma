verus! {

pub open spec fn matching_prefix(prompt: Seq<u8>, prefix: Seq<u8>) -> bool {
    prefix.len() <= prompt.len()
        && forall|i: int| 0 <= i < prefix.len() ==> #[trigger] prefix[i] == prompt[i]
}

pub open spec fn delimiter_end(prompt: Seq<u8>, length: int, end: int) -> bool {
    if length == prompt.len() {
        end == length
    } else {
        end == length + 2 && end <= prompt.len() && prompt[length] == b'\n'
            && prompt[length + 1] == b'\n'
    }
}

pub open spec fn guidance_end(prompt: Seq<u8>, prefix: Seq<u8>, end: int) -> bool {
    matching_prefix(prompt, prefix) && delimiter_end(prompt, prefix.len() as int, end)
}

pub open spec fn managed_guidance_prefix_rule(prompt: &[u8], prefix: &[u8], result: Option<usize>) -> bool {
    match result {
        Some(end) => guidance_end(prompt@, prefix@, end as int),
        None => !(exists|end: int| #[trigger] guidance_end(prompt@, prefix@, end)),
    }
}

pub open spec fn retained_guidance_end(prompt: Seq<u8>, retained: &[String], index: int, end: int) -> bool {
    guidance_end(prompt, vstd::utf8::encode_utf8(retained@[index]@), end)
}

pub open spec fn managed_prompt_owner_start_rule(
    prompt: &[u8], guidance: &[u8], retained: &[String], result: usize,
) -> bool {
    &&& result <= prompt.len()
    &&& forall|end: int| #[trigger] guidance_end(prompt@, guidance@, end) ==> end <= result
    &&& forall|index: int, end: int| 0 <= index < retained@.len()
        && #[trigger] retained_guidance_end(prompt@, retained, index, end) ==> end <= result
    &&& (result == 0 || guidance_end(prompt@, guidance@, result as int)
        || exists|index: int| 0 <= index < retained@.len()
            && #[trigger] retained_guidance_end(prompt@, retained, index, result as int))
}


pub open spec fn managed_prompt_separator_rule(owner: &str, result: &str) -> bool {
    if owner@.len() == 0 {
        result@ == ""@
    } else {
        result@ == "\n\n"@
    }
}

}
