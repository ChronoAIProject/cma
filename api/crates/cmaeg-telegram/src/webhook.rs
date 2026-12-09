use serde_json::Value;
use url::Url;

#[derive(Debug, PartialEq, Eq)]
pub enum WebhookError {
    NotSent,
    Refused,
    RateLimited(u64),
    Unknown,
}
impl WebhookError {
    pub fn settled(&self) -> bool {
        !matches!(self, Self::Unknown)
    }
}

pub fn validate_webhook(url: &str, secret: &str) -> Result<(), WebhookError> {
    let parsed = Url::parse(url).map_err(|_| WebhookError::NotSent)?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(WebhookError::NotSent);
    }
    if secret.is_empty()
        || secret.len() > 256
        || !secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(WebhookError::NotSent);
    }
    Ok(())
}

pub fn classify_webhook_response(status: u16, value: &Value) -> Result<(), WebhookError> {
    if (200..300).contains(&status) && value["ok"] == true && value["result"] == true {
        return Ok(());
    }
    // An HTTP status alone may come from a proxy. Require Telegram's exact
    // terminal error envelope and a matching status (or its HTTP-200 form).
    if value["ok"] == false {
        if let Some(code) = value["error_code"]
            .as_u64()
            .filter(|code| (400..500).contains(code))
        {
            if u64::from(status) == code || status == 200 {
                if code == 429 {
                    return value["parameters"]["retry_after"]
                        .as_u64()
                        .map(|seconds| WebhookError::RateLimited(seconds.clamp(1, 3600)))
                        .ok_or(WebhookError::Unknown)
                        .and_then(Err);
                }
                return Err(WebhookError::Refused);
            }
        }
    }
    Err(WebhookError::Unknown)
}
