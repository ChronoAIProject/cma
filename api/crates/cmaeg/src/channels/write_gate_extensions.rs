//! Compare the complete source topology and its credentials.
use cmaeg_core::channel::{ChannelDefinition, PartitionRule, Secret, Source};

/// Everything a source extension consists of: the sources, the partition
/// rule and the credentials those sources authenticate with. A write that
/// changes none of it introduces nothing an older image could not read
/// before.
#[derive(PartialEq)]
pub(super) struct SourceExtension<'a> {
    sources: &'a [Source],
    partition: &'a PartitionRule,
    channel_key: Option<&'a Secret>,
    telegram_bot_token: Option<&'a Secret>,
    discord_bot_token: Option<&'a Secret>,
    telegram_webhook_secret: Option<&'a Secret>,
    hmac_secrets: &'a [(String, Secret)],
}

impl<'a> SourceExtension<'a> {
    pub(super) fn of(definition: &'a ChannelDefinition) -> Self {
        let secrets = &definition.secrets;
        Self {
            sources: &definition.sources,
            partition: &definition.partition,
            channel_key: secrets.channel_key.as_ref(),
            telegram_bot_token: secrets.telegram_bot_token.as_ref(),
            discord_bot_token: secrets.discord_bot_token.as_ref(),
            telegram_webhook_secret: secrets.telegram_webhook_secret.as_ref(),
            hmac_secrets: &secrets.hmac_secrets,
        }
    }
}
