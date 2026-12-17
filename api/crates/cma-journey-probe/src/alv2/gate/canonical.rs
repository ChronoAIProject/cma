use serde_json::{Number, Value};

pub(super) fn write(value: &Value, output: &mut String) {
    match value {
        Value::Null => output.push_str("null"),
        Value::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
        Value::Number(number) => output.push_str(&serialize_number(number)),
        Value::String(string) => output.push_str(&encode_string(string)),
        Value::Array(values) => {
            output.push('[');
            for (index, value) in values.iter().enumerate() {
                if index != 0 {
                    output.push(',');
                }
                write(value, output);
            }
            output.push(']');
        }
        Value::Object(fields) => {
            let mut fields = fields.iter().collect::<Vec<_>>();
            fields.sort_unstable_by(|(left, _), (right, _)| {
                left.encode_utf16().cmp(right.encode_utf16())
            });
            output.push('{');
            for (index, (key, value)) in fields.into_iter().enumerate() {
                if index != 0 {
                    output.push(',');
                }
                output.push_str(&encode_string(key));
                output.push(':');
                write(value, output);
            }
            output.push('}');
        }
    }
}

fn encode_string(string: &str) -> String {
    serde_json::to_string(string).expect("JSON string")
}

fn serialize_number(number: &Number) -> String {
    if let Some(integer) = number.as_i64() {
        return integer.to_string();
    }
    let value = number.as_f64().expect("finite JSON number");
    if value == 0.0 {
        return "0".into();
    }
    if (1e-6..1e21).contains(&value.abs()) {
        return value.to_string();
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').expect("scientific exponent");
    if exponent.starts_with('-') {
        scientific
    } else {
        format!("{mantissa}e+{exponent}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_json_uses_utf16_keys_and_normalized_numbers() {
        let mut output = String::new();
        write(
            &json!({"\u{e000}": 1e-7, "\u{1f600}": [1.0, -0.0, 1e21], "a": 0.000_001}),
            &mut output,
        );
        assert_eq!(
            output,
            "{\"a\":0.000001,\"😀\":[1,0,1e+21],\"\u{e000}\":1e-7}"
        );
    }
}
