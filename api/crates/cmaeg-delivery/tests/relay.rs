use cmaeg_delivery::render::{
    model::{
        Block, BlockRenderingOutcome, Capabilities, ChoiceOption, Message, Platform, Renderer,
        RenderingOutcome,
    },
    relay::{LiteralText, RelayText},
};

fn input(text: Option<&str>) -> Message<'_> {
    Message {
        text,
        blocks: vec![],
        has_native_attachments: false,
        has_whatsapp_template: false,
    }
}
fn caps(buttons: &str, max_text_chars: u32) -> Capabilities<'_> {
    Capabilities {
        buttons,
        max_text_chars,
    }
}

#[test]
fn empty_fallback_preserves_media_and_template_suppression() {
    let mut message = input(None);
    assert_eq!(
        LiteralText.whole(&message, &caps("none", 100)).0.text,
        "Choose an option"
    );
    message.has_native_attachments = true;
    assert_eq!(LiteralText.whole(&message, &caps("none", 100)).0.text, "");
    message.has_native_attachments = false;
    message.has_whatsapp_template = true;
    assert_eq!(LiteralText.whole(&message, &caps("none", 100)).0.text, "");
    assert_eq!(
        LiteralText
            .whole(&input(Some("")), &caps("none", 100))
            .0
            .text,
        ""
    );
}

#[test]
fn native_choices_keep_prompt_and_fallback_numbers_keep_order() {
    let mut message = input(Some("Intro"));
    message.blocks.push(Block::Choice {
        prompt: "Pick",
        options: vec![ChoiceOption { label: "A" }, ChoiceOption { label: "B" }],
        multi: true,
    });
    for buttons in ["inline_keyboard", "native_card"] {
        let (part, report) = LiteralText.whole(&message, &caps(buttons, 100));
        assert_eq!(part.text, "Intro\n\nPick");
        assert_eq!(report.outcome, RenderingOutcome::Rendered);
    }
    let (part, report) = LiteralText.whole(&message, &caps("none", 100));
    assert_eq!(
        part.text,
        "Intro\n\nPick\n1) A\n2) B\n(pick several, e.g. 1,3)"
    );
    assert_eq!(
        report.blocks[0].outcome,
        BlockRenderingOutcome::Degraded {
            how: "numbered_text".into()
        }
    );
}

#[test]
fn utf16_chunks_keep_sentinel_and_clamp() {
    let message = input(Some("😀😀😀"));
    let (parts, report) = LiteralText.render(&message, &caps("none", 0));
    assert_eq!(
        parts.iter().map(|p| p.text.as_str()).collect::<String>(),
        "😀😀😀"
    );
    assert!(parts.iter().all(|p| p.text.encode_utf16().count() <= 2));
    assert_eq!(report.blocks.last().unwrap().index, u16::MAX);
    assert_eq!(
        report.blocks.last().unwrap().outcome,
        BlockRenderingOutcome::Degraded {
            how: format!("chunked:{}", parts.len())
        }
    );
    let long = "x".repeat(4001);
    assert_eq!(
        LiteralText
            .render(&input(Some(&long)), &caps("none", u32::MAX))
            .0
            .len(),
        2
    );
}

#[test]
fn ordinary_commonmark_preserves_source_bytes() {
    let source = "*hello* @everyone";
    let message = input(Some(source));
    let actual = RelayText.whole_for_platform(&message, &caps("none", 2), Platform::Other, true);
    assert_eq!(actual.0.text, source);
    assert_eq!(actual.1.outcome, RenderingOutcome::Rendered);
}

#[test]
fn attachment_fallback_hides_credentials_and_non_https_urls() {
    for reference in [
        "http://example.invalid/a.pdf",
        "https://user:secret@example.invalid/a.pdf",
    ] {
        let mut message = input(None);
        message.blocks.push(Block::Attachment {
            reference,
            caption: Some("File"),
        });
        assert_eq!(
            LiteralText.whole(&message, &caps("none", 100)).0.text,
            "File\n[attachment: a.pdf]"
        );
    }
}
