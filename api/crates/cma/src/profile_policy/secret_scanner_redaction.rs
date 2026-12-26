//! Text with what the scanner takes for a credential taken out of it.
//!
//! The scanner says where it found one by line and column, and its columns
//! are not to be relied on for long lines. So it is asked what it found,
//! every occurrence of that is replaced, and the text is scanned again
//! until nothing is found in it. What it found stays in this module and
//! is wiped when it has been used.
use super::{GitleaksScanner, MAX_INPUT_BYTES, SCAN_NAMING_NOTHING};
use serde::Deserialize;
use zeroize::{Zeroize, Zeroizing};

/// What stands in the text where something was taken out.
pub(crate) const REDACTED: &str = "[REDACTED]";
/// A report names what was found, so it can be as long as the text.
const MAX_FOUND_BYTES: usize = 2 * MAX_INPUT_BYTES;
/// Replacing what was found can join what is left into something the
/// scanner finds anew. Text that is not clean after this many scans is not
/// taken to be clean.
const MAX_SCANS: u32 = 4;

/// The scan asked for everywhere else, but with what is found named in
/// the report: it cannot be taken out of the text otherwise.
fn scan_naming_what_it_finds() -> Vec<&'static str> {
    let hides = |argument: &&str| argument.starts_with("--redact");
    SCAN_NAMING_NOTHING
        .into_iter()
        .filter(|a| !hides(a))
        .collect()
}

#[derive(Deserialize)]
struct Found {
    #[serde(rename = "Secret", default)]
    secret: String,
    #[serde(rename = "Match", default)]
    matched: String,
}

impl Drop for Found {
    fn drop(&mut self) {
        self.secret.zeroize();
        self.matched.zeroize();
    }
}

impl GitleaksScanner {
    /// `text` with every part the scanner takes for a credential replaced
    /// by `REDACTED`. `None` when the scanner cannot say that what is left
    /// is clean: it is missing, slow, answers what cannot be read, goes on
    /// finding something, or the text is too long.
    pub(crate) async fn redacted(&self, text: &str) -> Option<String> {
        if text.len() > MAX_INPUT_BYTES {
            return None;
        }
        let scans = async {
            let _slot = self.slots.acquire().await.ok()?;
            self.verify().await.ok()?;
            let scan = scan_naming_what_it_finds();
            let mut text = Zeroizing::new(text.to_owned());
            for _ in 0..MAX_SCANS {
                let scanned = self.run(&scan, text.as_bytes(), MAX_FOUND_BYTES).await;
                let (status, report) = scanned.ok()?;
                let report = Zeroizing::new(report);
                let found: Vec<Found> = serde_json::from_slice(&report).ok()?;
                match (status, found.is_empty()) {
                    (0, true) => return Some(std::mem::take(&mut *text)),
                    (42, false) => {}
                    _ => return None,
                }
                for found in &found {
                    let named = [&found.secret, &found.matched];
                    let mut named = named.into_iter().filter(|part| !part.is_empty());
                    // Replaced with an earlier finding already, when it
                    // is no longer in the text.
                    if let Some(part) = named.find(|part| text.contains(part.as_str())) {
                        text = Zeroizing::new(text.replace(part.as_str(), REDACTED));
                    } else if found.secret.is_empty() && found.matched.is_empty() {
                        return None;
                    }
                }
                if text.len() > MAX_INPUT_BYTES {
                    return None;
                }
            }
            None
        };
        tokio::time::timeout(self.timeout * MAX_SCANS, scans)
            .await
            .ok()?
    }
}
