//! Shared sanitization; chunking keeps each escape atom within UTF-16 limits.

use super::links::{links, Link, LinkKindInSource};

/// How Markdown punctuation reaches the destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TextStyle {
    /// Escape Markdown punctuation for destinations that parse the legacy
    /// relay dialect.
    Escaped,
    /// Keep punctuation literal for destinations that show plain text (Lark)
    /// or parse their own Markdown (Discord), so links stay intact.
    Literal,
    LarkPost,
    Discord,
}

pub(super) fn escaped(text: &str) -> String {
    atoms(text, TextStyle::Escaped).collect()
}

pub(super) fn literal(text: &str) -> String {
    atoms(text, TextStyle::Literal).collect()
}

pub(super) fn discord(text: &str) -> String {
    link_atoms(text, TextStyle::Discord, usize::MAX).concat()
}

pub(super) fn post_label(link: &Link<'_>) -> String {
    let label = clean_post_label(&link.label);
    if label.is_empty() {
        return clean_post_label(&link.target);
    }
    label
}

fn clean_post_label(label: &str) -> String {
    // Clean decoded characters before checking mentions, since removing a
    // control character can bring the pieces of a mention together.
    let clean: String = label
        .chars()
        .filter_map(|c| match c {
            '\n' | '\t' => Some(' '),
            c if hidden(c) || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}') => None,
            c => Some(c),
        })
        .collect();
    atoms(&clean, TextStyle::LarkPost).collect()
}

fn hidden(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        || (c.is_control() && !matches!(c, '\n' | '\t'))
}

/// Mention neutralization and control/bidi filtering apply in every style.
/// The literal style keeps `@` inside an `http(s)://` destination so links
/// such as profile URLs survive, except where it would spell a broadcast
/// mention.
fn atoms(text: &str, style: TextStyle) -> impl Iterator<Item = String> + '_ {
    let mut url_end = 0;
    text.char_indices().map(move |(at, scalar)| {
        if style != TextStyle::Escaped && at >= url_end {
            url_end = at + url_len(&text[at..]);
        }
        match scalar {
            '@' if style == TextStyle::LarkPost && text[at + 1..].starts_with('\u{200b}') => {
                "@".into()
            }
            '@' if at < url_end && !broadcast(&text[at + 1..]) => "@".into(),
            '@' => "@\u{200b}".into(),
            '<' => "‹".into(),
            '>' => "›".into(),
            c if hidden(c) => String::new(),
            c if style == TextStyle::Escaped && "\\_*`[]~|".contains(c) => format!("\\{c}"),
            c => c.to_string(),
        }
    })
}

/// Byte length of the `http(s)://` destination starting here, or zero.
fn url_len(rest: &str) -> usize {
    let scheme = ["https://", "http://"].into_iter().any(|scheme| {
        rest.get(..scheme.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
    });
    if !scheme {
        return 0;
    }
    rest.find(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"'))
        .unwrap_or(rest.len())
}

fn broadcast(after_at: &str) -> bool {
    after_at.starts_with("everyone") || after_at.starts_with("here")
}

/// These legacy relay formats preserve Markdown punctuation in the source.
pub fn literal_platform(platform: cmaeg_core::channel::Platform) -> bool {
    use cmaeg_core::channel::Platform;
    matches!(
        platform,
        Platform::Lark | Platform::Feishu | Platform::Discord
    )
}

pub(super) fn chunks(text: &str, limit: usize, style: TextStyle) -> Vec<String> {
    if style == TextStyle::Escaped {
        return chunk_atoms(atoms(text, style), limit);
    }
    chunk_atoms(link_atoms(text, style, limit).into_iter(), limit)
}

fn chunk_atoms(atoms: impl Iterator<Item = String>, limit: usize) -> Vec<String> {
    let mut result = Vec::new();
    let mut part = String::new();
    let mut units = 0;
    let mut paragraph = None;
    for atom in atoms {
        let size = atom.encode_utf16().count();
        if units + size > limit {
            if let Some(boundary) = paragraph.take() {
                let tail = part.split_off(boundary);
                result.push(std::mem::replace(&mut part, tail));
                units = part.encode_utf16().count();
            }
            if units + size > limit {
                result.push(std::mem::take(&mut part));
                units = 0;
            }
        }
        part.push_str(&atom);
        units += size;
        if part.ends_with("\n\n") {
            paragraph = Some(part.len());
        }
    }
    if !part.is_empty() {
        result.push(part);
    }
    result
}

fn link_atoms(text: &str, style: TextStyle, limit: usize) -> Vec<String> {
    let mut rendered = Vec::new();
    let mut start = 0;
    for link in links(text) {
        rendered.extend(atoms(&text[start..link.range.start], style));
        let trailing = text[link.range.end..].chars().next();
        let adjacent_punctuation =
            trailing.is_some_and(|c| super::links::cjk_punctuation(c) || c.is_ascii_punctuation());
        let source = literal(link.source);
        let protected_target = !link.target.contains("@everyone") && !link.target.contains("@here");
        let atom = if style == TextStyle::LarkPost && link.kind == LinkKindInSource::Reference {
            lark_inline_reference(&link)
        } else if protected_target && style != TextStyle::Literal {
            match link.kind {
                LinkKindInSource::Angle => format!("<{}>", link.target),
                LinkKindInSource::Markdown if link.source.contains("](<") => {
                    let label = literal(&link.label)
                        .replace('\\', "\\\\")
                        .replace('[', "\\[")
                        .replace(']', "\\]");
                    format!("[{label}](<{}>)", link.target)
                }
                LinkKindInSource::Bare if style != TextStyle::LarkPost && adjacent_punctuation => {
                    format!("<{}>", link.target)
                }
                _ => source,
            }
        } else {
            source
        };
        if atom.encode_utf16().count() > limit {
            rendered.extend(atoms(link.source, style));
        } else {
            rendered.push(atom);
        }
        start = link.range.end;
    }
    rendered.extend(atoms(&text[start..], style));
    rendered
}

fn lark_inline_reference(link: &Link<'_>) -> String {
    // Resolve the document's reference here so every post can parse its chunk
    // independently. Escape decoded label text and the destination for that parse.
    let mut inline = String::from("[");
    for c in post_label(link).chars() {
        if c.is_ascii_punctuation() {
            inline.push('\\');
        }
        inline.push(c);
    }
    inline.push_str("](<");
    inline.push_str(&link.target.replace('&', "&amp;").replace('@', "&#64;"));
    inline.push_str(">)");
    inline
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_keeps_the_link_in_one_part_when_it_fits() {
        let target = "https://example.test/a_(b)?x=1&y=2";
        let input = format!("{}（{target}）。", "中".repeat(40));
        let parts = chunks(&input, 50, TextStyle::Discord);
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|part| part.encode_utf16().count() <= 50));
        assert_eq!(parts[1], format!("<{target}>）。"));
        assert_eq!(
            parts.concat(),
            format!("{}（<{target}>）。", "中".repeat(40))
        );
    }

    #[test]
    fn lark_reference_links_keep_their_label_and_target_across_chunks() {
        let target = "https://example.test/文档_(v1)?q=1&copy;";
        let definition = "[指南]: <https://example.test/文档_(v1)?q=1&amp;copy;>";
        let filler = "🙂".repeat(1990);
        for (reference, label) in [
            (
                r"[使用 \[指南\] \*步骤\* &amp;copy;][指南]",
                "使用 [指南] *步骤* &copy;",
            ),
            ("[指南][]", "指南"),
            ("[指南]", "指南"),
        ] {
            for source in [
                format!("{reference}\n\n{filler}\n\n{definition}"),
                format!("{definition}\n\n{filler}\n\n{reference}"),
            ] {
                let parts = chunks(&source, 4000, TextStyle::LarkPost);
                assert!(parts.len() > 1);
                assert!(parts.iter().all(|part| part.encode_utf16().count() <= 4000));
                let mut anchors = Vec::new();
                for part in parts {
                    let (_, payload) = super::super::lark::content(&part, None);
                    if let Some(rows) = payload["en_us"]["content"].as_array() {
                        anchors.extend(
                            rows.iter()
                                .filter_map(serde_json::Value::as_array)
                                .flatten()
                                .filter(|row| row["tag"] == "a")
                                .cloned(),
                        );
                    }
                }
                assert_eq!(
                    anchors,
                    [serde_json::json!({"tag": "a", "text": label, "href": target})],
                    "{reference}"
                );
            }
        }
    }
}
