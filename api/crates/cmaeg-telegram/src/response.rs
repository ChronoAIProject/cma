//! Bot API envelopes preserve the distinct confirmation rules for sends and edits.
use crate::Error;
use serde_json::Value;

#[derive(Clone, Copy)]
pub enum ResponseKind {
    Call,
    MediaEdit,
}

pub fn classify_response(status: u16, value: Value, kind: ResponseKind) -> Result<Value, Error> {
    if status == 429 || value["error_code"] == 429 {
        return Err(Error::RateLimited(
            value["parameters"]["retry_after"]
                .as_u64()
                .unwrap_or(1)
                .clamp(1, 3600),
        ));
    }
    if !(200..300).contains(&status) || value["ok"] != true {
        return Err(
            if (400..500).contains(&status)
                && !(matches!(kind, ResponseKind::MediaEdit) && status == 408)
            {
                Error::Rejected
            } else {
                Error::Unconfirmed
            },
        );
    }
    match kind {
        ResponseKind::Call => value.get("result").cloned().ok_or(Error::Unconfirmed),
        ResponseKind::MediaEdit => Ok(value["result"].clone()),
    }
}
