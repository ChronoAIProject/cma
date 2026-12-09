//! Rendering inputs borrow display text; they carry no schema or send authority.

pub struct Message<'a> {
    pub text: Option<&'a str>,
    pub blocks: Vec<Block<'a>>,
    pub has_native_attachments: bool,
    pub has_whatsapp_template: bool,
}

pub struct Capabilities<'a> {
    pub buttons: &'a str,
    pub max_text_chars: u32,
}

pub enum Block<'a> {
    Text {
        text: &'a str,
    },
    Card {
        title: &'a str,
        body: Option<&'a str>,
        fields: Vec<Field<'a>>,
        image: Option<&'a str>,
    },
    Buttons {
        options: Vec<ChoiceOption<'a>>,
    },
    Choice {
        prompt: &'a str,
        options: Vec<ChoiceOption<'a>>,
        multi: bool,
    },
    Form {
        fields: Vec<FormField<'a>>,
    },
    Attachment {
        reference: &'a str,
        caption: Option<&'a str>,
    },
    Link {
        url: &'a str,
        label: Option<&'a str>,
    },
}

pub struct Field<'a> {
    pub label: &'a str,
    pub value: &'a str,
}

pub struct ChoiceOption<'a> {
    pub label: &'a str,
}

pub struct FormField<'a> {
    pub label: &'a str,
    pub required: bool,
}

#[derive(Clone, Copy)]
pub enum Platform {
    Discord,
    Lark,
    Feishu,
    Other,
}

pub fn literal_platform(platform: Platform) -> bool {
    matches!(
        platform,
        Platform::Lark | Platform::Feishu | Platform::Discord
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPart {
    pub text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RenderingReport {
    pub outcome: RenderingOutcome,
    pub blocks: Vec<BlockRendering>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RenderingOutcome {
    Rendered,
    Degraded,
}

#[derive(Debug, PartialEq, Eq)]
pub struct BlockRendering {
    pub index: u16,
    pub outcome: BlockRenderingOutcome,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BlockRenderingOutcome {
    Exact,
    Degraded { how: String },
}

pub trait Renderer {
    fn render(
        &self,
        message: &Message<'_>,
        capabilities: &Capabilities<'_>,
    ) -> (Vec<RenderedPart>, RenderingReport);
}
