//! Admission of generated follow-up suggestions into the reply set.

use serde::Deserialize;

use crate::{bounded_scalar_count, title_control};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("suggestion_quality_spec.rs");

/// Whole suggestions that carry no request of their own.
const GENERIC: &[&str] = &[
    "continue",
    "go on",
    "tell me more",
    "what next",
    "继续",
    "请继续",
    "还有吗",
];

/// Phrases that join a second request to the first.
const JOINS: &[&str] = &[
    " and then ",
    " also ",
    " as well as ",
    "以及",
    "并且",
    "同时",
    "然后",
    "并",
];

/// Terms that promise a file, link or publication.
const RESOURCE_CLAIMS: &[&str] = &[
    "://",
    "/",
    "\\",
    ".md",
    ".pdf",
    ".doc",
    ".xlsx",
    ".csv",
    ".txt",
    ".png",
    ".zip",
    ".ppt",
    ".js",
    ".py",
    ".rs",
    ".json",
    ".yaml",
    "download",
    "upload",
    "publish",
    "deploy",
    "send the",
    "open the file",
    "saved file",
    "created file",
    "下载",
    "上传",
    "发布",
    "部署",
    "发送",
    "打开文件",
    "生成的文件",
    "保存的文件",
];

/// Openings that speak for the owner about facts we do not know.
const PERSONAL_CLAIMS: &[&str] = &[
    "i am ",
    "i have ",
    "i can ",
    "i never ",
    "i already ",
    "我从未",
    "我已经",
    "我会",
    "我没有",
    "我是",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Candidates {
    suggestions: Vec<Candidate>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Candidate {
    text: String,
    evidence: String,
}

/// Decode the generated suggestions and keep, in order, those that the goal or answer supports.
/// An unreadable or oversized response is `None`. A readable one can keep nothing.
// formal: core — Read each candidate's claims from its text, then admit it by the decided rules. | suggestion_quality::suggestion_admitted
pub fn candidates(output: &str, goal: &str, answer: &str) -> Option<Vec<String>> {
    if !suggestion_output_fits(output) {
        return None;
    }
    let parsed: Candidates = serde_json::from_str(output).ok()?;
    if !suggestion_count_fits(parsed.suggestions.len()) {
        return None;
    }
    let supported = |fragment: &str| goal.contains(fragment) || answer.contains(fragment);
    let mut accepted = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    for Candidate { text, evidence } in parsed.suggestions {
        let normalized = text.to_lowercase();
        let claims = SuggestionClaims {
            generic: GENERIC.contains(&normalized.trim_end_matches(['.', '?', '。', '？', '!'])),
            several: suggestion_asks_several(
                text.contains([';', '；', '\n'])
                    || JOINS.iter().any(|join| normalized.contains(join)),
                text.matches(['?', '？']).count(),
                normalized.contains(" and "),
                normalized.starts_with("compare "),
            ),
            resource: RESOURCE_CLAIMS.iter().any(|term| normalized.contains(term)),
            unsupported_number: text
                .split(|character: char| !character.is_ascii_digit())
                .any(|number| !number.is_empty() && !supported(number)),
            personal: PERSONAL_CLAIMS
                .iter()
                .any(|prefix| normalized.starts_with(prefix)),
        };
        let grounded = suggestion_evidence_fits(&evidence) && supported(&evidence);
        if !suggestion_admitted(grounded, suggestion_text_shape(&text), claims) {
            continue;
        }
        let key: String = normalized.chars().filter(|c| c.is_alphanumeric()).collect();
        if suggestion_is_new(&key, &keys) {
            keys.push(key);
            accepted.push(text);
        }
    }
    Some(accepted)
}

// Rule — Read a suggestion response only up to 4096 UTF-8 bytes.
// The byte slice supplies Verus with a length that fits in usize.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures suggestion_output_rule(output, fits)))]
pub fn suggestion_output_fits(output: &str) -> bool {
    output.as_bytes().len() <= 4096
}

// Rule — A response offers at most three suggestions, whatever their quality.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures suggestion_count_rule(count, fits)))]
pub fn suggestion_count_fits(count: usize) -> bool {
    count <= 3
}

// Rule — Quoted evidence has at least four scalars and at most 240 UTF-8 bytes.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures suggestion_evidence_rule(evidence, fits)))]
pub fn suggestion_evidence_fits(evidence: &str) -> bool {
    bounded_scalar_count(evidence, 4) == 4 && evidence.as_bytes().len() <= 240
}

// Rule — A suggestion has 8 to 180 scalars, no control scalar and no whitespace at either end.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures suggestion_text_shape_rule(text, fits)))]
pub fn suggestion_text_shape(text: &str) -> bool {
    let scalars = bounded_scalar_count(text, 181);
    let mut edges = text.chars();
    let trimmed = match edges.next() {
        None => true,
        Some(first) => {
            !first.is_whitespace() && !edges.next_back().unwrap_or(first).is_whitespace()
        }
    };
    let controls = text.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == suggestion_control(character)))]
        |character: char| title_control(character),
    );
    (8..=180).contains(&scalars) && trimmed && !controls
}

// Rule — A suggestion asks for several things when it separates or joins requests, asks two questions, or uses a plain "and" outside a comparison.
#[cfg_attr(verus_keep_ghost, verus_spec(several => ensures suggestion_several_rule(joined, questions, plain_and, comparison, several)))]
pub fn suggestion_asks_several(
    joined: bool,
    questions: usize,
    plain_and: bool,
    comparison: bool,
) -> bool {
    joined || questions > 1 || (plain_and && !comparison)
}

/// Reasons to refuse a suggestion that its own text gives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuggestionClaims {
    pub generic: bool,
    pub several: bool,
    pub resource: bool,
    pub unsupported_number: bool,
    pub personal: bool,
}

// Rule — Admit only a well-formed suggestion with quoted evidence and none of the refused claims.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures suggestion_admitted_rule(grounded, shaped, claims, admitted)))]
pub fn suggestion_admitted(grounded: bool, shaped: bool, claims: SuggestionClaims) -> bool {
    grounded
        && shaped
        && !claims.generic
        && !claims.several
        && !claims.resource
        && !claims.unsupported_number
        && !claims.personal
}

// Rule — Keep only the first of the suggestions that share a comparison key.
#[cfg_attr(verus_keep_ghost, verus_spec(new => ensures suggestion_is_new_rule(key, accepted@, new)))]
pub fn suggestion_is_new(key: &str, accepted: &[String]) -> bool {
    !accepted.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(same: bool => ensures same == (key@ == existing@)))]
        |existing| key == existing.as_str(),
    )
}
