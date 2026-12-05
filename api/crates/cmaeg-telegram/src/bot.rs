use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Rejected,
    RateLimited(u64),
    Unconfirmed,
}
#[derive(Debug, Clone)]
pub struct BotIdentity {
    pub id: String,
    pub username: Option<String>,
    pub first_name: String,
    pub can_manage_bots: bool,
}

pub fn positive_id(value: &Value) -> Result<String, Error> {
    value
        .as_i64()
        .filter(|id| *id > 0)
        .map(|id| id.to_string())
        .ok_or(Error::Unconfirmed)
}

pub fn parse_bot_identity(value: &Value) -> Result<BotIdentity, Error> {
    if value["is_bot"] != true {
        return Err(Error::Unconfirmed);
    }
    let id = positive_id(&value["id"])?;
    let first_name = value["first_name"]
        .as_str()
        .filter(|name| !name.is_empty() && name.len() <= 256)
        .ok_or(Error::Unconfirmed)?
        .to_owned();
    let username = value
        .get("username")
        .map(|name| {
            name.as_str()
                .filter(|name| {
                    (5..=32).contains(&name.len())
                        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
                .map(str::to_owned)
                .ok_or(Error::Unconfirmed)
        })
        .transpose()?;
    Ok(BotIdentity {
        id,
        username,
        first_name,
        can_manage_bots: value["can_manage_bots"] == true,
    })
}
