use crate::{supported_action, valid_ref, ValidationError as Error};

pub fn validate_ping(payload: &serde_json::Value) -> Result<(), Error> {
    if !payload.get("zen").is_some_and(serde_json::Value::is_string)
        || payload
            .get("hook_id")
            .and_then(serde_json::Value::as_u64)
            .is_none()
        || !payload
            .get("hook")
            .is_some_and(serde_json::Value::is_object)
        || payload.get("action").is_some()
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub fn validate_event(payload: &serde_json::Value, event: &str) -> Result<bool, Error> {
    let action = payload.get("action").and_then(serde_json::Value::as_str);
    if (payload.get("issue").is_some() && payload.get("comment").is_none() && event != "issues")
        || (payload.get("pull_request").is_some()
            && payload.get("review").is_none()
            && payload.get("comment").is_none()
            && payload.get("thread").is_none()
            && event != "pull_request")
    {
        return Err(Error::Invalid);
    }
    let mut supported = false;
    if matches!(event, "issues" | "pull_request") {
        let action = action
            .filter(|action| valid_ref(action))
            .ok_or(Error::Invalid)?;
        if payload.get("comment").is_some()
            || payload.get("review").is_some()
            || payload.get("thread").is_some()
        {
            return Err(Error::Invalid);
        }
        let object = match event {
            "issues" if payload.get("pull_request").is_none() => payload.get("issue"),
            "pull_request" if payload.get("issue").is_none() => payload.get("pull_request"),
            _ => None,
        }
        .ok_or(Error::Invalid)?;
        if object
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .is_none_or(|id| id == 0)
            || object
                .get("number")
                .and_then(serde_json::Value::as_u64)
                .is_none_or(|number| number == 0)
        {
            return Err(Error::Invalid);
        }
        supported = supported_action(event, action);
    }
    Ok(supported)
}

pub fn validate_webhook_media_type(
    content_type: &str,
    content_encoding: Option<&str>,
) -> Result<(), Error> {
    let mut media = content_type.split(';').map(str::trim);
    if !media
        .next()
        .is_some_and(|value| value.eq_ignore_ascii_case("application/json"))
    {
        return Err(Error::Invalid);
    }
    if let Some(parameter) = media.next() {
        let (name, value) = parameter.split_once('=').ok_or(Error::Invalid)?;
        if !name.trim().eq_ignore_ascii_case("charset")
            || !value.trim().trim_matches('"').eq_ignore_ascii_case("utf-8")
            || media.next().is_some()
        {
            return Err(Error::Invalid);
        }
    }
    if content_encoding.is_some_and(|encoding| !encoding.eq_ignore_ascii_case("identity")) {
        return Err(Error::Invalid);
    }
    Ok(())
}
