use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn control(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn has_control(text: Seq<char>) -> bool {
    exists |index: int| 0 <= index < text.len() && control(#[trigger] text[index])
}

pub open spec fn unpadded(text: Seq<char>) -> bool {
    text.len() == 0 || (!text[0].is_whitespace() && !text.last().is_whitespace())
}

pub open spec fn control_text_rule(value: &str, result: bool) -> bool {
    result == has_control(value@)
}

pub open spec fn unpadded_text_rule(value: &str, result: bool) -> bool {
    result == unpadded(value@)
}

pub open spec fn exact_target_id_rule(value: &str, maximum: usize, result: bool) -> bool {
    result == (1 <= value.spec_bytes().len() <= maximum
        && value@ != "."@ && value@ != ".."@ && !has_control(value@) && unpadded(value@))
}

pub open spec fn connection_reference_rule<E>(value: &str, unavailable: E, result: Result<(), E>) -> bool {
    let allowed = 1 <= value.spec_bytes().len() <= 4096
        && value@ != "."@ && value@ != ".."@ && !has_control(value@);
    match result {
        Ok(()) => allowed,
        Err(error) => !allowed && error == unavailable,
    }
}

}
