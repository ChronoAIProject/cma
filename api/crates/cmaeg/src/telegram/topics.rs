//! Exact forum-topic operations. No caller-selected chat or topic reaches this adapter.
use super::{Error, TelegramClient};
use cmaeg_core::channel::Secret;
use serde_json::json;

/// Keep unit-variant bytes stable: existing close/reopen ledger hashes use them.
/// Rename includes the exact name, so reusing its key with another name conflicts.
#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mutation<'a> {
    Close,
    Reopen,
    Rename { name: &'a str },
}

use cmaeg_telegram::topics as protocol;
pub(crate) use cmaeg_telegram::topics::{valid_chat, valid_topic, CreatedTopic, Scope};

impl TelegramClient {
    pub(crate) async fn create_topic(
        &self,
        token: &Secret,
        bot: &str,
        chat: &str,
        name: &str,
    ) -> Result<CreatedTopic, Error> {
        if !super::media_token_matches(token, bot) || !valid_chat(chat) {
            return Err(Error::Rejected);
        }
        cmaeg_core::thread_lifecycle::CreateThreadRequest {
            name: name.into(),
            auto_archive_duration: None,
        }
        .validate_telegram()
        .map_err(|_| Error::Rejected)?;
        let value = self
            .call(
                token,
                "createForumTopic",
                &json!({"chat_id":chat,"name":name}),
            )
            .await?;
        protocol::parse_created_topic(&value, name)
    }
    /// Requires administrator rights even for a creator-owned topic.
    /// Reads are completed before the shared tool performs its final custody check.
    pub(crate) async fn topic_permissions(
        &self,
        token: &Secret,
        bot: &str,
        chat: &str,
    ) -> Result<(), Error> {
        if !super::media_token_matches(token, bot) || !valid_chat(chat) {
            return Err(Error::Rejected);
        }
        let identity = self.get_me(token).await?;
        if identity.id != bot {
            return Err(Error::Rejected);
        }
        let value = self
            .call(token, "getChat", &json!({"chat_id":chat}))
            .await?;
        protocol::validate_forum(&value, chat)?;
        let value = self
            .call(
                token,
                "getChatMember",
                &json!({"chat_id":chat,"user_id":bot.parse::<i64>().map_err(|_| Error::Rejected)?}),
            )
            .await?;
        protocol::validate_topic_member(&value, bot)
    }

    pub(crate) async fn manage_topic(
        &self,
        token: &Secret,
        bot: &str,
        chat: &str,
        topic: &Scope,
        action: Mutation<'_>,
    ) -> Result<(), Error> {
        if !super::media_token_matches(token, bot)
            || !valid_chat(chat)
            || matches!(topic, Scope::Numbered(id) if !valid_topic(id))
        {
            return Err(Error::Rejected);
        }
        let action = match action {
            Mutation::Close => protocol::Mutation::Close,
            Mutation::Reopen => protocol::Mutation::Reopen,
            Mutation::Rename { name } => {
                // Telegram accepts 128 characters; the shared public contract is 100.
                if name.trim().is_empty()
                    || name.chars().count() > 100
                    || name.chars().any(cmaeg_core::activity::forbidden_text_char)
                {
                    return Err(Error::Rejected);
                }
                protocol::Mutation::Rename { name }
            }
        };
        let (method, body) = protocol::mutation_request(chat, topic, action)?;
        let result = self.call(token, method, &body).await?;
        if result != true {
            return Err(Error::Unconfirmed);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn topic_consent_preserves_original_typed_source_bytes_and_chat_local_scope_rules() {
        let legacy = r#"{"type":"telegram","bot_id":"77","admission":{"type":"all"}}"#;
        let mut source: cmaeg_core::channel::Source = serde_json::from_str(legacy).unwrap();
        assert_eq!(serde_json::to_string(&source).unwrap(), legacy);
        let cmaeg_core::channel::Source::Telegram {
            topic_lifecycle, ..
        } = &mut source
        else {
            panic!()
        };
        *topic_lifecycle = true;
        assert_eq!(
            serde_json::to_string(&crate::telegram::messaging_source(&source)).unwrap(),
            legacy
        );
        assert!(valid_chat("-100"));
        assert!(valid_topic("123"));
        for topic in ["1", "0", "-1", "0123", "+123"] {
            assert!(!valid_topic(topic));
        }
        for chat in ["0", "100", "-0100", "+100"] {
            assert!(!valid_chat(chat));
        }
    }
}
