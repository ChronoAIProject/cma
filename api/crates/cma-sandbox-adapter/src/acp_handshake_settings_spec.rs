use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn settings_control_scalar(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || (127 <= code && code < 160)
}

pub open spec fn handshake_text_prefix(
    text: Seq<char>, rest: Seq<char>, directory: bool, first: bool, trailing_space: bool,
) -> bool {
    let consumed = text.len() - rest.len();
    &&& 0 <= consumed <= text.len()
    &&& rest =~= text.skip(consumed)
    &&& first == (consumed == 0)
    &&& forall |i: int| 0 <= i < consumed ==> !settings_control_scalar(#[trigger] text[i])
    &&& consumed > 0 ==> if directory { text[0] == '/' } else { !text[0].is_whitespace() }
    &&& trailing_space == (!directory && consumed > 0 && text[consumed - 1].is_whitespace())
}

pub open spec fn handshake_text_rule(text: &str, directory: bool, allowed: bool) -> bool {
    allowed <==> {
        &&& 1 <= text.spec_bytes().len() <= if directory { 4_096usize } else { 128usize }
        &&& forall |i: int| 0 <= i < text@.len() ==> !settings_control_scalar(#[trigger] text@[i])
        &&& if directory {
            text@[0] == '/'
        } else {
            !text@[0].is_whitespace() && !text@[text@.len() - 1].is_whitespace()
        }
    }
}

pub open spec fn handshake_settings_rule(
    cwd: &str, mode: Option<&str>, recovered_sequence: Option<u64>,
    has_refresh: bool, has_prompt: bool, allowed: bool,
) -> bool {
    allowed <==> {
        &&& handshake_text_rule(cwd, true, true)
        &&& match mode {
            None => true,
            Some(mode) => handshake_text_rule(mode, false, true),
        }
        &&& match recovered_sequence {
            None => true,
            Some(sequence) => sequence > 0 && has_refresh && !has_prompt,
        }
    }
}

}
