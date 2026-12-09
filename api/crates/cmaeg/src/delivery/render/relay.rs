//! Compatibility entry points; protocol conversion stays in this crate.
use super::{bridge, RenderedPart, Renderer};
use crate::tools::Capabilities;
use cmaeg_core::{
    channel::Platform,
    message::{OutboundMessage, RenderingReport},
};
use cmaeg_delivery::render::{model::Renderer as _, relay as pure};

pub struct RelayText;
impl RelayText {
    pub fn whole(
        &self,
        message: &OutboundMessage,
        capabilities: &Capabilities,
    ) -> (RenderedPart, RenderingReport) {
        bridge::result(pure::RelayText.whole(
            &bridge::message(message),
            &bridge::capabilities(capabilities),
        ))
    }
    pub fn whole_with_commonmark(
        &self,
        message: &OutboundMessage,
        capabilities: &Capabilities,
        commonmark: bool,
    ) -> (RenderedPart, RenderingReport) {
        bridge::result(pure::RelayText.whole_with_commonmark(
            &bridge::message(message),
            &bridge::capabilities(capabilities),
            commonmark,
        ))
    }
    pub(in crate::delivery) fn whole_for_platform(
        &self,
        message: &OutboundMessage,
        capabilities: &Capabilities,
        platform: Platform,
        commonmark: bool,
    ) -> (RenderedPart, RenderingReport) {
        bridge::result(pure::RelayText.whole_for_platform(
            &bridge::message(message),
            &bridge::capabilities(capabilities),
            bridge::platform(platform),
            commonmark,
        ))
    }
}
impl Renderer for RelayText {
    fn render(
        &self,
        message: &OutboundMessage,
        capabilities: &Capabilities,
    ) -> (Vec<RenderedPart>, RenderingReport) {
        bridge::result(pure::RelayText.render(
            &bridge::message(message),
            &bridge::capabilities(capabilities),
        ))
    }
}

pub struct LiteralText;
impl LiteralText {
    pub fn whole(
        &self,
        message: &OutboundMessage,
        capabilities: &Capabilities,
    ) -> (RenderedPart, RenderingReport) {
        bridge::result(pure::LiteralText.whole(
            &bridge::message(message),
            &bridge::capabilities(capabilities),
        ))
    }
}
impl Renderer for LiteralText {
    fn render(
        &self,
        message: &OutboundMessage,
        capabilities: &Capabilities,
    ) -> (Vec<RenderedPart>, RenderingReport) {
        bridge::result(pure::LiteralText.render(
            &bridge::message(message),
            &bridge::capabilities(capabilities),
        ))
    }
}

pub(in crate::delivery) struct DiscordText;
impl DiscordText {
    pub(in crate::delivery) fn whole(
        &self,
        message: &OutboundMessage,
        capabilities: &Capabilities,
    ) -> (RenderedPart, RenderingReport) {
        bridge::result(pure::DiscordText.whole(
            &bridge::message(message),
            &bridge::capabilities(capabilities),
        ))
    }
}
impl Renderer for DiscordText {
    fn render(
        &self,
        message: &OutboundMessage,
        capabilities: &Capabilities,
    ) -> (Vec<RenderedPart>, RenderingReport) {
        bridge::result(pure::DiscordText.render(
            &bridge::message(message),
            &bridge::capabilities(capabilities),
        ))
    }
}

pub(crate) struct LarkText;
impl Renderer for LarkText {
    fn render(
        &self,
        message: &OutboundMessage,
        capabilities: &Capabilities,
    ) -> (Vec<RenderedPart>, RenderingReport) {
        bridge::result(pure::LarkText.render(
            &bridge::message(message),
            &bridge::capabilities(capabilities),
        ))
    }
}
