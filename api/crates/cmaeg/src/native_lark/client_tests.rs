use super::{
    test_support::{credentials, identity},
    *,
};
use crate::net::exchange::{HttpReply, TransportError};
use crate::{
    delivery::render::{lark::TextKind, LarkText, Renderer},
    tools::Capabilities,
};
use cmaeg_core::channel::{LarkRegion, NativeLarkReply, Secret};
use cmaeg_core::{
    ids::RecordId,
    message::OutboundMessage,
    seal::native_lark_effect::{NativeLarkEffectAuthority, NativeLarkEffectTarget},
};
use futures_util::future::BoxFuture;
use reqwest::{header::HeaderMap, Method, StatusCode, Url};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn native_lark_and_feishu_send_clickable_links_with_exact_labels() {
    let target = "https://example.test/a_b?x=1&y=2";
    for region in [LarkRegion::Lark, LarkRegion::Feishu] {
        for (source, label, prefix, suffix) in [
            (target.to_owned(), target, "", ""),
            (format!("[预订 _服务_]({target})"), "预订 服务", "", ""),
            (
                format!("查看（{target}），继续。"),
                target,
                "查看（",
                "），继续。",
            ),
            (format!("See ({target})."), target, "See (", ")."),
        ] {
            let io =
                fake(json!({"code":0,"data":{"message_id":"om_sent","chat_id":"oc_native_chat"}}));
            let mut destination = reply();
            destination.identity.region = region;
            Client::production()
                .unwrap()
                .with_transport(io.clone())
                .send_text(&Secret::new("fixture-token"), &destination, &source, None)
                .await
                .unwrap();
            let calls = io.calls.lock().unwrap();
            assert_eq!(calls.len(), 1);
            let wire = &calls[0].3;
            assert_eq!(wire["msg_type"], "post", "{region:?}: {source}");
            let content: Value = serde_json::from_str(wire["content"].as_str().unwrap()).unwrap();
            let mut expected = Vec::new();
            if !prefix.is_empty() {
                expected.push(json!({"tag":"text","text":prefix}));
            }
            expected.push(json!({"tag":"a","text":label,"href":target}));
            if !suffix.is_empty() {
                expected.push(json!({"tag":"text","text":suffix}));
            }
            assert_eq!(
                content["en_us"]["content"],
                json!([expected]),
                "{region:?}: {source}"
            );
        }
    }
}

#[tokio::test]
async fn native_lark_posts_clean_decoded_link_labels_at_each_write() {
    let token = Secret::new("fixture-token");
    let target = "https://example.test/guide?lang=zh&rev=2";
    let source = format!("[指南 😀 &#64;here &#x202e;&#127;步骤 @作者]({target})");
    let message: OutboundMessage = serde_json::from_value(json!({"text":source})).unwrap();
    let (parts, _) = LarkText.render(&message, &Capabilities::native_lark());
    assert_eq!(parts.len(), 1);
    let text = &parts[0].text;
    let expected = json!({"en_us":{"content":[[
        {"tag":"a","text":"指南 😀 @\u{200b}here 步骤 @\u{200b}作者","href":target}
    ]]}});
    for region in [LarkRegion::Lark, LarkRegion::Feishu] {
        let mut reply = reply();
        reply.identity.region = region;
        let row = json!({
            "message_id": "om_sent",
            "chat_id": reply.chat_id,
            "msg_type": "post",
            "deleted": false,
            "sender": {
                "sender_type": "app",
                "id_type": "app_id",
                "id": reply.identity.app_id,
                "tenant_key": reply.identity.tenant_key,
            }
        });
        let io = fake(json!({"code":0,"data":row}));
        Client::production()
            .unwrap()
            .with_transport(io.clone())
            .send_text(&token, &reply, text, None)
            .await
            .unwrap();
        assert_post(&io, Method::POST, &expected);

        let mut thread_row = row.clone();
        thread_row["thread_id"] = "omt_new".into();
        thread_row["root_id"] = reply.message_id.clone().into();
        thread_row["parent_id"] = reply.message_id.clone().into();
        let io = fake(json!({"code":0,"data":thread_row}));
        Client::production()
            .unwrap()
            .with_transport(io.clone())
            .start_thread_text(&token, &reply, None, text, None)
            .await
            .unwrap();
        assert_post(&io, Method::POST, &expected);
        assert_eq!(io.calls.lock().unwrap()[0].3["reply_in_thread"], true);

        let authority = NativeLarkEffectAuthority {
            reply,
            record_id: RecordId::new("record_fixture").unwrap(),
            target: NativeLarkEffectTarget::Confirmed { editable: true },
            original_sha256: "a".repeat(64),
            authority_sha256: "b".repeat(64),
            observed_at: 1,
            expires_at: 2,
        };
        let mut edit_row = row;
        edit_row["message_id"] = authority.reply.message_id.clone().into();
        edit_row["body"] = json!({"content":expected.to_string()});
        let io = fake(json!({"code":0,"data":edit_row}));
        let edited = Client::production()
            .unwrap()
            .with_transport(io.clone())
            .effect_edit(&token, &authority, text, TextKind::Post)
            .await;
        assert_post(&io, Method::PUT, &expected);
        edited.unwrap();
    }
}

fn assert_post(io: &Fake, method: Method, expected: &Value) {
    let calls = io.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    let (actual_method, _, _, wire) = &calls[0];
    assert_eq!(*actual_method, method);
    assert_eq!(wire["msg_type"], "post");
    let content: Value = serde_json::from_str(wire["content"].as_str().unwrap()).unwrap();
    assert_eq!(&content, expected);
}

struct Fake {
    calls: Mutex<Vec<(Method, Url, HeaderMap, Value)>>,
    bot: String,
    response: Value,
    status: StatusCode,
}
impl Transport for Fake {
    fn exchange(
        &self,
        method: Method,
        url: Url,
        headers: HeaderMap,
        body: Vec<u8>,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        let result = if url.path() == "/open-apis/auth/v3/tenant_access_token/internal" {
            json!({"code":0,"tenant_access_token":"fixture-native-access-token","expire":7200})
        } else if url.path() == "/open-apis/bot/v3/info" {
            json!({"code":0,"bot":{"open_id":self.bot}})
        } else {
            self.response.clone()
        };
        self.calls.lock().unwrap().push((
            method,
            url,
            headers,
            if body.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&body).unwrap()
            },
        ));
        Box::pin(async move {
            Ok(HttpReply::new(
                self.status,
                serde_json::to_vec(&result).unwrap(),
            ))
        })
    }
}
fn fake(response: Value) -> Arc<Fake> {
    Arc::new(Fake {
        calls: Mutex::default(),
        bot: "ou_native_bot".into(),
        response,
        status: StatusCode::OK,
    })
}
fn reply() -> NativeLarkReply {
    NativeLarkReply {
        identity: identity(),
        chat_id: "oc_native_chat".into(),
        message_id: "om_original".into(),
        thread_id: None,
        revision: "0".repeat(64),
        mentioned: false,
    }
}
#[tokio::test]
async fn regional_custody_uses_only_pinned_custom_app_token_and_independent_bot_identity() {
    for region in [LarkRegion::Lark, LarkRegion::Feishu] {
        let io = fake(Value::Null);
        let client = Client::production().unwrap().with_transport(io.clone());
        let mut identity = identity();
        identity.region = region;
        client
            .verify_custody(&identity, &credentials())
            .await
            .unwrap();
        let calls = io.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        for (_, url, _, _) in calls.iter() {
            assert_eq!(url.origin().ascii_serialization(), region.origin());
        }
        assert_eq!(calls[0].0, Method::POST);
        assert_eq!(calls[0].3["app_id"], identity.app_id);
        assert_eq!(calls[0].3["app_secret"], credentials().app_secret.as_str());
        assert!(!calls[0].2.contains_key("authorization"));
        assert_eq!(calls[1].0, Method::GET);
        assert_eq!(
            calls[1].2["authorization"],
            "Bearer fixture-native-access-token"
        );
        assert!(calls[1].3.is_null());
    }
    let mut io = fake(Value::Null);
    Arc::get_mut(&mut io).unwrap().bot = "ou_other_bot".into();
    assert!(Client::production()
        .unwrap()
        .with_transport(io)
        .verify_custody(&identity(), &credentials())
        .await
        .is_err());
}
#[tokio::test]
async fn native_text_receipts_require_exact_chat_thread_and_new_message_without_retry() {
    let good = json!({"code":0,"data":{"message_id":"om_sent","chat_id":"oc_native_chat"}});
    for mutation in [
        "good",
        "wrong_chat",
        "same_message",
        "missing_message",
        "wrong_thread",
        "api_error",
    ] {
        let mut response = good.clone();
        match mutation {
            "wrong_chat" => response["data"]["chat_id"] = "oc_other".into(),
            "same_message" => response["data"]["message_id"] = "om_original".into(),
            "missing_message" => response["data"]["message_id"] = Value::Null,
            "wrong_thread" => response["data"]["thread_id"] = "omt_other".into(),
            "api_error" => response["code"] = 999.into(),
            _ => {}
        }
        let io = fake(response);
        let client = Client::production().unwrap().with_transport(io.clone());
        let result = client
            .send_text(&Secret::new("fixture-token"), &reply(), "hello", None)
            .await;
        assert_eq!(result.is_ok(), mutation == "good");
        let calls = io.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].3["receive_id"], "oc_native_chat");
        assert_eq!(calls[0].3["msg_type"], "text");
        assert_eq!(calls[0].3["content"], json!({"text":"hello"}).to_string());
    }
    let mut destination = reply();
    destination.thread_id = Some("omt_thread".into());
    let io = fake(
        json!({"code":0,"data":{"message_id":"om_sent","chat_id":"oc_native_chat","thread_id":"omt_thread"}}),
    );
    Client::production()
        .unwrap()
        .with_transport(io.clone())
        .send_text(
            &Secret::new("fixture-token"),
            &destination,
            "thread reply",
            None,
        )
        .await
        .unwrap();
    let calls = io.calls.lock().unwrap();
    assert_eq!(
        calls[0].1.path(),
        "/open-apis/im/v1/messages/om_original/reply"
    );
    assert_eq!(calls[0].3["reply_in_thread"], true);
    assert!(calls[0].3.get("receive_id").is_none());
}
#[tokio::test]
async fn redirect_rate_limit_and_malformed_success_never_trigger_a_second_write() {
    for status in [
        StatusCode::TEMPORARY_REDIRECT,
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::INTERNAL_SERVER_ERROR,
        StatusCode::OK,
    ] {
        let mut io = fake(json!({"unexpected":"shape"}));
        Arc::get_mut(&mut io).unwrap().status = status;
        let result = Client::production()
            .unwrap()
            .with_transport(io.clone())
            .send_text(&Secret::new("fixture-token"), &reply(), "hello", None)
            .await;
        assert!(result.is_err());
        assert_eq!(io.calls.lock().unwrap().len(), 1);
    }
}
