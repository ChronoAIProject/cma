use crate::ValidationError as Error;
use serde::{Deserialize, Serialize};

/// The only GitHub data allowed to cross the gateway/provider boundary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GithubProjection {
    pub delivery_id: String,
    pub event: String,
    pub action: Option<String>,
    pub installation_id: u64,
    pub repository: GithubRepository,
    pub number: u64,
    pub html_url: String,
    pub sender: GithubSender,
    pub state: Option<String>,
    pub merged: Option<bool>,
    pub draft: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GithubRepository {
    pub id: u64,
    pub full_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GithubSender {
    pub login: String,
    pub r#type: Option<String>,
}

pub fn compact_projection(
    payload: &serde_json::Value,
    _app_ref: &str,
    delivery_id: &str,
    event: &str,
    action: Option<&str>,
    installation_id: u64,
) -> Result<GithubProjection, Error> {
    let object = match event {
        "issues" => payload.get("issue"),
        "pull_request" => payload.get("pull_request"),
        _ => None,
    }
    .and_then(serde_json::Value::as_object)
    .ok_or(Error::Invalid)?;
    let repository = payload
        .get("repository")
        .and_then(serde_json::Value::as_object)
        .ok_or(Error::Invalid)?;
    let sender = payload
        .get("sender")
        .and_then(serde_json::Value::as_object)
        .ok_or(Error::Invalid)?;
    let string = |value: Option<&serde_json::Value>| {
        value.and_then(serde_json::Value::as_str).map(str::to_owned)
    };
    Ok(GithubProjection {
        delivery_id: delivery_id.into(),
        event: event.into(),
        action: action.map(str::to_owned),
        installation_id,
        repository: GithubRepository {
            id: repository
                .get("id")
                .and_then(serde_json::Value::as_u64)
                .ok_or(Error::Invalid)?,
            full_name: bounded_identifier(
                string(repository.get("full_name")).ok_or(Error::Invalid)?,
                201,
                |value| {
                    let mut parts = value.split('/');
                    parts.next().is_some_and(valid_component)
                        && parts.next().is_some_and(valid_component)
                        && parts.next().is_none()
                },
            )?,
        },
        number: object
            .get("number")
            .and_then(serde_json::Value::as_u64)
            .ok_or(Error::Invalid)?,
        html_url: github_html_url(string(object.get("html_url")).ok_or(Error::Invalid)?)?,
        sender: GithubSender {
            login: bounded_identifier(
                string(sender.get("login")).ok_or(Error::Invalid)?,
                101,
                valid_component,
            )?,
            r#type: string(sender.get("type"))
                .map(|value| {
                    bounded_identifier(value, 33, |value| {
                        value
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                    })
                })
                .transpose()?,
        },
        state: string(object.get("state"))
            .map(|value| {
                bounded_identifier(value, 33, |value| {
                    value
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
                })
            })
            .transpose()?,
        merged: object.get("merged").and_then(serde_json::Value::as_bool),
        draft: object.get("draft").and_then(serde_json::Value::as_bool),
    })
}

fn valid_component(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn bounded_identifier(
    value: String,
    max_exclusive: usize,
    valid: impl FnOnce(&str) -> bool,
) -> Result<String, Error> {
    if value.is_empty() || value.len() >= max_exclusive || !valid(&value) {
        return Err(Error::Invalid);
    }
    Ok(value)
}

fn github_html_url(value: String) -> Result<String, Error> {
    let url = url::Url::parse(&value).map_err(|_| Error::Invalid)?;
    if value.len() > 2048
        || url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || url.username() != ""
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::Invalid);
    }
    Ok(value)
}
