//! Platform rendering is separate from transport and send authority.
mod bridge;
pub mod custom;
pub(crate) mod lark;
mod relay;
#[expect(
    unused_imports,
    reason = "Transitional text re-exports remain intact after renderer extraction."
)]
mod text;
use crate::tools::Capabilities;
use cmaeg_core::message::{OutboundMessage, RenderingReport};
pub(super) use relay::DiscordText;
pub(crate) use relay::LarkText;
pub use relay::{LiteralText, RelayText};
pub use text::literal_platform;

pub use cmaeg_delivery::render::model::RenderedPart;
pub trait Renderer {
    fn render(
        &self,
        message: &OutboundMessage,
        capabilities: &Capabilities,
    ) -> (Vec<RenderedPart>, RenderingReport);
}
