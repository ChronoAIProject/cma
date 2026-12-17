//! Interaction card value types and opaque callback locator decoding.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhatsappKind {
    Button,
    List,
}

impl WhatsappKind {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Button => "cw1b:",
            Self::List => "cw1l:",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Destination {
    pub outbound_id: String,
    pub platform_id: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Denied,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub block: String,
    pub id: String,
    pub selected: Vec<String>,
}

pub fn decode(value: &str) -> Result<(String, usize, Option<u64>), Error> {
    if value.len() > 64 {
        return Err(Error::Denied);
    }
    let mut parts = value.split(':');
    let kind = parts.next();
    if !matches!(
        kind,
        Some("ce1" | "cl1" | "clf1" | "cnl1" | "cnlf1" | "cw1b" | "cw1l" | "cd1")
    ) {
        return Err(Error::Denied);
    }
    let id =
        uuid::Uuid::parse_str(parts.next().ok_or(Error::Denied)?).map_err(|_| Error::Denied)?;
    let revision = if kind != Some("ce1") {
        Some(
            parts
                .next()
                .ok_or(Error::Denied)?
                .parse::<u64>()
                .ok()
                .filter(|v| *v > 0)
                .ok_or(Error::Denied)?,
        )
    } else {
        None
    };
    let index = parts
        .next()
        .ok_or(Error::Denied)?
        .parse()
        .map_err(|_| Error::Denied)?;
    if id.get_version_num() != 4 || parts.next().is_some() {
        return Err(Error::Denied);
    }
    Ok((id.to_string(), index, revision))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_parses_v4_locators_and_rejects_malformed_inputs() {
        let id = uuid::Uuid::new_v4();
        let simple = id.simple().to_string();
        assert_eq!(
            decode(&format!("ce1:{simple}:2")).unwrap(),
            (id.to_string(), 2, None)
        );
        assert_eq!(
            decode(&format!("cd1:{simple}:3:0")).unwrap(),
            (id.to_string(), 0, Some(3))
        );
        assert_eq!(decode(&format!("cd1:{simple}:0:0")), Err(Error::Denied));
        assert_eq!(decode(&format!("unknown:{simple}:1:0")), Err(Error::Denied));
        assert_eq!(
            decode("ce1:00000000000000000000000000000000:0"),
            Err(Error::Denied)
        );
        assert_eq!(decode(&"a".repeat(65)), Err(Error::Denied));
    }
}
