pub mod checked_projection {
    pub use crate::projection_rules::{
        accepted_number, finite_f32, finite_f64, origin_count_allowed, parsed_origin_allowed,
        project_optional, project_origin_list, retain_origin, valid_origin_authority,
        valid_origin_bytes, Number,
    };
    pub use crate::projection_rules::ParsedOrigin;
    pub use crate::redaction::{public_value_wire, PublicValue, PublicValueWire};
    use vstd::prelude::*;

    verus! {

    pub open spec fn public_value_wire_rule(value: &PublicValue, wire: PublicValueWire) -> bool {
        match (value, wire) {
            (PublicValue::Null, PublicValueWire::Unit) => true,
            (PublicValue::Boolean(original), PublicValueWire::Boolean(actual)) => *original == actual,
            (PublicValue::Text(original), PublicValueWire::Text(actual)) => original@ == actual@,
            (PublicValue::List(original), PublicValueWire::List(actual)) => original@ =~= actual@,
            _ => false,
        }
    }

    pub open spec fn float32_rule(bits: u32, allowed: bool) -> bool {
        allowed == (bits < 0x7f80_0000 || 0x8000_0000 <= bits < 0xff80_0000)
    }

    pub open spec fn float64_rule(bits: u64, allowed: bool) -> bool {
        allowed == (bits < 0x7ff0_0000_0000_0000
            || 0x8000_0000_0000_0000 <= bits < 0xfff0_0000_0000_0000)
    }

    pub open spec fn number_rule(number: Number, result: Option<Number>) -> bool {
        let accepted = match number {
            Number::Float32(bits) => float32_rule(bits, true),
            Number::Float64(bits) => float64_rule(bits, true),
            _ => true,
        };
        result == if accepted { Some(number) } else { None }
    }

    #[verifier::prophetic]
    pub open spec fn optional_available<T, P, F: FnOnce(T) -> Option<P>>(
        input: Option<T>, project: F,
    ) -> bool {
        match input {
            None => true,
            Some(value) => project.requires((value,)),
        }
    }

    #[verifier::prophetic]
    pub open spec fn optional_rule<T, P, F: FnOnce(T) -> Option<P>>(
        input: Option<T>, null: P, project: F, result: Option<P>,
    ) -> bool {
        match input {
            None => result == Some(null),
            Some(value) => project.ensures((value,), result),
        }
    }

    pub open spec fn origin_byte(byte: u8) -> bool {
        33 <= byte <= 126 && byte != b'@' && byte != b'?' && byte != b'#'
            && byte != b'%' && byte != b'\\' && byte != b'"'
    }

    pub open spec fn origin_bytes_rule(bytes: Seq<u8>, accepted: bool) -> bool {
        accepted == (bytes.len() <= 255
            && forall|index: int| 0 <= index < bytes.len() ==> origin_byte(#[trigger] bytes[index]))
    }

    pub open spec fn origin_count_rule(count: usize, allowed: bool) -> bool {
        allowed == (count < 9)
    }

    pub open spec fn origin_authority_rule(bytes: Seq<u8>, accepted: bool) -> bool {
        accepted == (bytes.len() > 0 && bytes[0] != b'/'
            && forall |i: int| 0 <= i && i + 1 < bytes.len() ==> #[trigger] bytes[i] != b'/')
    }

    pub open spec fn parsed_origin_rule(
        scheme_allowed: bool,
        host_present: bool,
        credentials_absent: bool,
        query_and_fragment_absent: bool,
        root_path: bool,
        length: usize,
        allowed: bool,
    ) -> bool {
        !allowed == (!scheme_allowed || !host_present || !credentials_absent
            || !query_and_fragment_absent || !root_path || length > 255)
    }

    pub open spec fn accepted_origin_rule(
        original: &str, parsed: ParsedOrigin, accepted: Option<&str>,
    ) -> bool {
        let acceptable = (parsed.scheme@ == "http"@ || parsed.scheme@ == "https"@)
            && parsed.host_present && parsed.username@.len() == 0 && !parsed.password_present
            && !parsed.query_present && !parsed.fragment_present && parsed.path@ == "/"@
            && parsed.normalized_len < 256;
        accepted == if acceptable { Some(original) } else { None }
    }

    #[verifier::prophetic]
    pub open spec fn origin_parser_available<'a, T, P, F: Fn(&'a T) -> Option<P>>(
        inputs: &'a [T], parse: F,
    ) -> bool {
        &&& inputs@.len() < 9 ==> forall |index: int| 0 <= index < inputs@.len() ==>
            #[trigger] parse.requires((&inputs@[index],))
        &&& forall |index: int, origin: P| 0 <= index < inputs@.len()
            && #[trigger] parse.ensures((&inputs@[index],), Some(origin)) ==>
                !parse.ensures((&inputs@[index],), None)
    }

    #[verifier::prophetic]
    pub open spec fn origin_list_rule<'a, T, P, F: Fn(&'a T) -> Option<P>>(
        inputs: &'a [T], parse: F, output: Option<Vec<P>>,
    ) -> bool {
        let count = inputs@.len();
        match output {
            None => count >= 9 || exists |index: int| 0 <= index < count
                && #[trigger] parse.ensures((&inputs@[index],), None),
            Some(values) => count < 9 && values@.len() == count
                && forall |index: int| 0 <= index < count ==>
                    #[trigger] parse.ensures((&inputs@[index],), Some(values@[index])),
        }
    }

    }
}
