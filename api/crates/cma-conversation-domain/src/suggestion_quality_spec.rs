use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn suggestion_output_rule(output: &str, fits: bool) -> bool {
    fits <==> output.spec_bytes().len() <= 4096
}

pub open spec fn suggestion_count_rule(count: usize, fits: bool) -> bool {
    fits <==> count < 4
}

pub open spec fn suggestion_evidence_rule(evidence: &str, fits: bool) -> bool {
    fits <==> 4 <= evidence@.len() && evidence.spec_bytes().len() <= 240
}

pub open spec fn suggestion_control(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn suggestion_text_shape_rule(text: &str, fits: bool) -> bool {
    fits <==> {
        &&& 8 <= text@.len() <= 180
        &&& !text@[0].is_whitespace()
        &&& !text@.last().is_whitespace()
        &&& forall |i: int| 0 <= i < text@.len() ==> !suggestion_control(#[trigger] text@[i])
    }
}

pub open spec fn suggestion_several_rule(
    joined: bool, questions: usize, plain_and: bool, comparison: bool, several: bool,
) -> bool {
    !several <==> !joined && questions < 2 && (plain_and ==> comparison)
}

pub open spec fn suggestion_admitted_rule(
    grounded: bool, shaped: bool, claims: SuggestionClaims, admitted: bool,
) -> bool {
    let refused = claims.generic || claims.several || claims.resource
        || claims.unsupported_number || claims.personal;
    admitted <==> grounded && shaped && !refused
}

pub open spec fn suggestion_is_new_rule(key: &str, accepted: Seq<String>, new: bool) -> bool {
    new <==> forall |i: int| 0 <= i < accepted.len() ==> (#[trigger] accepted[i])@ != key@
}

}
