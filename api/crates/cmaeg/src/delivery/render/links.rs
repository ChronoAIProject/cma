//! Recognize HTTP links before sending them through a platform text dialect.

use linkify::{LinkFinder, LinkKind};
use pulldown_cmark::{Event, LinkType, Parser, Tag, TagEnd};
use std::ops::Range;

pub(super) struct Link<'a> {
    pub(super) range: Range<usize>,
    pub(super) target: String,
    pub(super) label: String,
    pub(super) kind: LinkKindInSource,
    pub(super) source: &'a str,
}

#[derive(PartialEq, Eq)]
pub(super) enum LinkKindInSource {
    Bare,
    Angle,
    Markdown,
    Reference,
}

pub(super) fn links(source: &str) -> Vec<Link<'_>> {
    let parser = Parser::new(source);
    let mut protected = Vec::new();
    protected.extend(
        parser
            .reference_definitions()
            .iter()
            .map(|(_, def)| def.span.clone()),
    );
    let mut links = Vec::new();
    let mut active: Option<Link<'_>> = None;
    let mut image_depth = 0;
    for (event, range) in parser.into_offset_iter() {
        match event {
            Event::Start(Tag::Link {
                dest_url,
                link_type,
                ..
            }) if image_depth == 0 => {
                protected.push(range.clone());
                if safe_target(&dest_url) {
                    active = Some(Link {
                        source: &source[range.clone()],
                        range,
                        target: dest_url.into_string(),
                        label: String::new(),
                        kind: match link_type {
                            LinkType::Autolink => LinkKindInSource::Angle,
                            LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut => {
                                LinkKindInSource::Reference
                            }
                            _ => LinkKindInSource::Markdown,
                        },
                    });
                }
            }
            Event::Start(Tag::Image { .. }) => {
                protected.push(range);
                image_depth += 1;
            }
            Event::End(TagEnd::Image) => image_depth -= 1,
            Event::End(TagEnd::Link) => {
                if let Some(link) = active.take().filter(|link| !link.label.is_empty()) {
                    links.push(link);
                }
            }
            Event::Text(value) => {
                if let Some(link) = &mut active {
                    link.label.push_str(&value);
                }
            }
            Event::Code(value) => {
                if let Some(link) = &mut active {
                    link.label.push_str(&value);
                }
                protected.push(range);
            }
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock)
            | Event::InlineHtml(_)
            | Event::Html(_) => {
                protected.push(range);
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(link) = &mut active {
                    link.label.push(' ');
                }
            }
            _ => {}
        }
    }

    protected.sort_unstable_by_key(|range| range.start);
    let mut start = 0;
    for range in protected
        .into_iter()
        .chain(std::iter::once(source.len()..source.len()))
    {
        if start < range.start {
            links.extend(bare_links(source, start..range.start));
        }
        start = start.max(range.end);
    }
    links.sort_unstable_by_key(|link| link.range.start);
    links
}

fn bare_links(source: &str, range: Range<usize>) -> Vec<Link<'_>> {
    let mut finder = LinkFinder::new();
    finder.kinds(&[LinkKind::Url]);
    let mut start = range.start;
    let mut found = Vec::new();
    // Text adjacent to CJK punctuation is often written without spaces.
    // Explicit Markdown destinations remain free to contain those characters.
    for piece in source[range].split_inclusive(cjk_punctuation) {
        let text = piece.strip_suffix(cjk_punctuation).unwrap_or(piece);
        for link in finder.links(text).filter(|link| safe_target(link.as_str())) {
            let target = link.as_str();
            found.push(Link {
                range: start + link.start()..start + link.end(),
                target: target.to_owned(),
                label: target.to_owned(),
                kind: LinkKindInSource::Bare,
                source: target,
            });
        }
        start += piece.len();
    }
    found
}

pub(super) fn cjk_punctuation(c: char) -> bool {
    "，。！？；：、（）【】《》〈〉「」『』“”‘’…".contains(c)
}

fn safe_target(target: &str) -> bool {
    !target.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, '<' | '>' | '\\' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }) && url::Url::parse(target).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}
