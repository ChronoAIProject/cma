//! Native interactive transport: own-app sends and exact-message PATCH only.
use super::{Client, Error};
use cmaeg_core::channel::{NativeLarkReply, Secret};
use cmaeg_lark::native_lark::cards;
use reqwest::Method;
use serde_json::Value;
impl Client {
    pub(crate) async fn send_card(
        &self,
        token: &Secret,
        reply: &NativeLarkReply,
        card: &Value,
        uuid: Option<&str>,
    ) -> Result<String, Error> {
        cards::check_send(reply, card)?;
        self.send_content(token, reply, "interactive", card.clone(), uuid)
            .await
    }
    pub(crate) async fn card_message(
        &self,
        token: &Secret,
        reply: &NativeLarkReply,
    ) -> Result<(), Error> {
        reply.validate().map_err(|_| Error::Invalid)?;
        let value = self
            .call(
                &reply.identity,
                Method::GET,
                &format!(
                    "/open-apis/im/v1/messages/{}?user_id_type=open_id",
                    reply.message_id
                ),
                Some(token),
                None,
            )
            .await?;
        cards::check_message(&value, reply)
    }
    pub(crate) async fn patch_card(
        &self,
        token: &Secret,
        reply: &NativeLarkReply,
        card: &Value,
    ) -> Result<(), Error> {
        reply.validate().map_err(|_| Error::Invalid)?;
        let body = cards::patch_body(card)?;
        let value = self
            .call(
                &reply.identity,
                Method::PATCH,
                &format!("/open-apis/im/v1/messages/{}", reply.message_id),
                Some(token),
                Some(body),
            )
            .await?;
        cards::confirm_patch(&value)
    }
}
