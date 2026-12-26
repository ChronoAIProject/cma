//! What leaves for a Guild workspace is looked through first, and what
//! looks like a credential is taken out of it: this service's own kinds
//! and those of its identity source by their shape, and every other kind
//! by the scanner the deployment carries. Text the scanner cannot vouch
//! for does not leave at all.
use crate::profile_policy::{GitleaksScanner, REDACTED};
use layer2_core::guild_shares::work::GuildScreen;

/// The kinds an Agent can come by where it runs, each as the code that
/// issues it writes it. This service's own are an Agent's access to its
/// tools, to a channel's tools, and to a relayed tool, which is an id
/// and its signature. Then whatever the identity source issues, and the
/// secret that signs what a web hook receives.
const OWN: [Shape; 6] = [
    ("cma_at_", hex),
    ("cma_ct_", hex),
    ("cma_pt_", hex_parts),
    ("nyxid_", marked),
    ("nyx_", marked),
    ("whsec_", base64),
];
/// How one kind begins, and how many of the bytes after that are its
/// body.
type Shape = (&'static str, fn(&[u8]) -> usize);
/// A body shorter than this is a word that happens to begin the same way.
const MIN_BODY_BYTES: usize = 16;

fn run(rest: &[u8], of: fn(u8) -> bool) -> usize {
    rest.iter().take_while(|byte| of(**byte)).count()
}

fn hex(rest: &[u8]) -> usize {
    run(rest, |byte| byte.is_ascii_hexdigit())
}

fn hex_parts(rest: &[u8]) -> usize {
    run(rest, |byte| byte.is_ascii_hexdigit() || byte == b'_')
}

fn base64(rest: &[u8]) -> usize {
    run(rest, |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_')
    })
}

/// The identity source puts a short lowercase mark before most of its
/// bodies, which are hexadecimal digits or the letters, digits, `-` and
/// `_` of URL-safe encoding, and it adds kinds over time. So its kinds
/// are told by what every such body has: a digit or a capital somewhere
/// in a run of those characters. What it names its tools and fields is
/// lowercase words alone, or begins with a second `_`, and stays. A long
/// name with a digit in it goes too, which is the cheaper mistake.
fn marked(rest: &[u8]) -> usize {
    let length = run(rest, |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
    });
    let body = &rest[..length];
    let made = |byte: &u8| byte.is_ascii_digit() || byte.is_ascii_uppercase();
    if body.first() != Some(&b'_') && body.iter().any(made) {
        length
    } else {
        0
    }
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// `text` without anything shaped like one of this service's own
/// credentials.
fn own_removed(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut clean = String::with_capacity(text.len());
    let (mut copied, mut at) = (0, 0);
    while at < bytes.len() {
        let begins = at == 0 || !word(bytes[at - 1]);
        let found = OWN.iter().filter(|_| begins).find_map(|(prefix, body)| {
            let rest = bytes[at..].strip_prefix(prefix.as_bytes())?;
            let length = body(rest);
            (length >= MIN_BODY_BYTES).then_some(prefix.len() + length)
        });
        match found {
            Some(length) => {
                clean.push_str(&text[copied..at]);
                clean.push_str(REDACTED);
                at += length;
                copied = at;
            }
            None => at += 1,
        }
    }
    clean.push_str(&text[copied..]);
    clean
}

pub(crate) struct GuildAnswerScreen(GitleaksScanner);

impl GuildAnswerScreen {
    /// With the scanner the deployment's image carries.
    pub(crate) fn production() -> Self {
        Self(GitleaksScanner::production())
    }
}

#[async_trait::async_trait]
impl GuildScreen for GuildAnswerScreen {
    async fn screened(&self, text: &str) -> Option<String> {
        let text = zeroize::Zeroizing::new(own_removed(text));
        self.0.redacted(&text).await
    }
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::Scanner as TestScanner;
