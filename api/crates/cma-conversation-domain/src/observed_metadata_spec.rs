use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn observed_control(character: char) -> bool {
    let code = character as u32;
    code < 0x20 || 0x7f <= code <= 0x9f
}

pub open spec fn observed_text(text: &str) -> bool {
    forall |i: int| 0 <= i < text@.len() ==> !observed_control(#[trigger] text@[i])
}

pub open spec fn observed_directory_rule(path: &str, valid: bool) -> bool {
    valid <==> path.spec_bytes().len() <= 4096 && observed_text(path) && path@.len() > 0 && path@[0] == '/'
}

pub open spec fn observed_description_rule(text: &str, valid: bool) -> bool {
    valid <==> text.spec_bytes().len() <= 4096 && observed_text(text)
        && exists |i: int| 0 <= i < text@.len() && !(#[trigger] text@[i]).is_whitespace()
}

pub open spec fn observed_turn_rule(id: &str, valid: bool) -> bool {
    valid <==> 0 < id.spec_bytes().len() <= 256 && observed_text(id)
}

pub open spec fn replaced_description_rule(
    held: DescriptionOrigin, held_setup: bool, next: DescriptionOrigin, replaces: bool,
) -> bool {
    !replaces <==> !(next is Title) && (held is Title || (held is Preview && !held_setup))
}

pub open spec fn setup_preview_rule(
    origin: DescriptionOrigin, repeated: bool, prompt: Option<PreviewedPrompt>, setup_turn: Option<u64>,
    active: Option<u64>, is_setup: bool,
) -> bool {
    let matched = prompt is Some && setup_turn is Some && prompt->Some_0.same_text
        && (prompt->Some_0.current ==> active == setup_turn);
    is_setup <==> origin is Preview && (matched || (prompt is None && repeated))
}

}
