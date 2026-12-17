//! Strict whole-modal decoding with the service's interaction refusal type.
use super::{lark_form::Submitted, Error};
use cmaeg_core::message::OutboundMessage;
use serde_json::Value;

pub(crate) use cmaeg_discord::discord::form_values::valid;

pub(crate) fn submitted(message: &OutboundMessage, components: &Value) -> Result<Submitted, Error> {
    cmaeg_discord::discord::form_values::submitted(message, components).map_err(|_| Error::Denied)
}
