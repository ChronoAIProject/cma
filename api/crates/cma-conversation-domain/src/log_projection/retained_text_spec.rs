use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retained_model_control(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn retained_model_rule(model: Option<&str>, valid: bool) -> bool {
    valid == match model {
        None => true,
        Some(value) => {
            let text = value@;
            &&& value.spec_bytes().len() <= 256
            &&& text.len() > 0 ==> !text[0].is_whitespace() && !text.last().is_whitespace()
            &&& forall |i: int| 0 <= i < text.len() ==> {
                let scalar = #[trigger] text[i];
                (scalar as u32) >= 32 && !((scalar as u32) >= 127 && (scalar as u32) < 160)
            }
        },
    }
}

pub open spec fn retained_native_id_rule(id: &str, valid: bool) -> bool {
    valid == (id.spec_bytes().len() <= 512
        && exists |i: int| 0 <= i < id@.len() && !(#[trigger] id@[i]).is_whitespace())
}

}
