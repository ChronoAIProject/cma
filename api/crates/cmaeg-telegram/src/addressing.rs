pub fn valid_token(value: &str) -> bool {
    value.split_once(':').is_some_and(|(id, key)| {
        id.parse::<i64>().is_ok_and(|id| id > 0)
            && !key.is_empty()
            && key.len() <= 256
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

pub fn route(bot_id: &str, chat_id: &str) -> String {
    format!("telegram:{bot_id}:{chat_id}")
}
pub fn route_chat<'a>(route: &'a str, bot_id: &str) -> Option<&'a str> {
    let (bot, chat) = route.strip_prefix("telegram:")?.split_once(':')?;
    (bot == bot_id
        && chat
            .parse::<i64>()
            .is_ok_and(|id| id != 0 && id.to_string() == chat))
    .then_some(chat)
}
