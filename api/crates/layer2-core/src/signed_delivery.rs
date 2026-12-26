//! A delivery another service signs and sends to this one, and what became
//! of it. The sender has no sign-in here: its signature is its only proof,
//! so a delivery reaches whoever judges it exactly as it arrived.
//!
//! How a sender signs, and what it sends, is not known here. Each sender
//! has its own intake outside this crate.
use async_trait::async_trait;

/// One delivery, exactly as it arrived.
#[derive(Debug, Clone, Copy)]
pub struct SignedDelivery<'a> {
    /// Request headers by lower-case name, repeated ones repeated.
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
}

impl<'a> SignedDelivery<'a> {
    /// The header `name`, if it was sent exactly once.
    pub fn header(&self, name: &str) -> Option<&'a str> {
        let mut sent = self.headers.iter().filter(|(key, _)| key == name);
        let (_, value) = sent.next()?;
        sent.next().is_none().then_some(value.as_str())
    }
}

/// The time a sender says it signed at: whole seconds since 1970, written
/// in decimal digits and nothing else. A sign, a space or a fraction makes
/// it no time at all.
pub fn signing_seconds(text: &str) -> Option<u64> {
    let digits = text.bytes().all(|byte| byte.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten()
}

/// What became of a delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryOutcome {
    /// Recorded, recorded before, or nothing this service acts on. The
    /// sender need not send it again.
    Accepted,
    /// Not shown to come from the sender.
    Unauthentic,
    /// Not something that can be read.
    Malformed,
    /// Could not be recorded. The sender should send it again.
    Unavailable,
}

#[async_trait]
pub trait DeliveryIntake: Send + Sync {
    /// Judges one delivery. What is kept of it is durable before
    /// `Accepted` is given.
    async fn deliver(&self, delivery: SignedDelivery<'_>) -> DeliveryOutcome;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_counts_only_when_it_came_once() {
        let headers = vec![
            ("x-one".to_owned(), "a".to_owned()),
            ("x-two".to_owned(), "b".to_owned()),
            ("x-two".to_owned(), "c".to_owned()),
        ];
        let delivery = SignedDelivery {
            headers: &headers,
            body: b"",
        };
        assert_eq!(delivery.header("x-one"), Some("a"));
        assert_eq!(delivery.header("x-two"), None);
        assert_eq!(delivery.header("x-three"), None);
        // Names are matched as they are kept, in lower case.
        assert_eq!(delivery.header("X-One"), None);
    }

    #[test]
    fn a_signing_time_is_decimal_digits_and_nothing_else() {
        assert_eq!(signing_seconds("1798099200"), Some(1_798_099_200));
        assert_eq!(signing_seconds("0"), Some(0));
        assert_eq!(signing_seconds("007"), Some(7));
        assert_eq!(signing_seconds("18446744073709551615"), Some(u64::MAX));
        for refused in [
            "",
            " ",
            "+5",
            "-5",
            " 5",
            "5 ",
            "5.0",
            "1e3",
            "0x10",
            "\u{0663}",
            "18446744073709551616",
        ] {
            assert_eq!(signing_seconds(refused), None, "{refused:?}");
        }
    }
}
