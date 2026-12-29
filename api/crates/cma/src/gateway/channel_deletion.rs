use layer2_core::bots::BotError;
use reqwest::{Response, StatusCode};

pub(super) fn valid_channel(channel: &str, version: u64) -> bool {
    valid_id(channel, 512) && version > 0
}

pub(super) fn valid_id(value: &str, maximum: usize) -> bool {
    !value.is_empty()
        && value.len() <= maximum
        && value.trim() == value
        && !matches!(value, "." | "..")
        && !value.chars().any(char::is_control)
}

pub(super) fn gateway_protocol(response: &Response) -> bool {
    response
        .headers()
        .get("cmaeg-protocol-version")
        .is_some_and(|value| value == "1")
}

pub(super) fn interactive_delete(response: &Response) -> Result<(), BotError> {
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(BotError::Forbidden),
        StatusCode::OK | StatusCode::NO_CONTENT | StatusCode::NOT_FOUND
            if gateway_protocol(response) =>
        {
            Ok(())
        }
        StatusCode::CONFLICT => Err(BotError::Conflict),
        _ => Err(BotError::Unavailable),
    }
}
