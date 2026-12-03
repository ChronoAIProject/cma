//! Shared finite-case and immutable evidence types.
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

mod schema;
pub use schema::*;

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("invalid qualification evidence {0}")]
pub struct Invalid(pub &'static str);

macro_rules! string_type {
    ($name:ident, $valid:expr) => {
        #[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);
        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, Invalid> {
                let value = value.into();
                if ($valid)(&value) {
                    Ok(Self(value))
                } else {
                    Err(Invalid(stringify!($name)))
                }
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl TryFrom<String> for $name {
            type Error = Invalid;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }
        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
string_type!(Id, |s: &str| s.len() <= 128
    && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
    && s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)));
string_type!(Sha, |s: &str| hex(s, 64));
string_type!(Commit, |s: &str| hex(s, 40));
string_type!(Utc, |s: &str| s.ends_with('Z')
    && s.len() >= 20
    && s.len() <= 30
    && s.as_bytes().get(10) == Some(&b'T')
    && time::OffsetDateTime::parse(
        s,
        &time::format_description::well_known::Rfc3339
    )
    .is_ok());

impl Utc {
    pub fn unix_ns(&self) -> i128 {
        time::OffsetDateTime::parse(
            self.as_str(),
            &time::format_description::well_known::Rfc3339,
        )
        .expect("validated UTC")
        .unix_timestamp_nanos()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Ns(u128);
impl Ns {
    pub const MAX: u128 = 999_999_999_999_999_999_999_999_999_999;
    pub fn new(value: u128) -> Result<Self, Invalid> {
        if value <= Self::MAX {
            Ok(Self(value))
        } else {
            Err(Invalid("Ns"))
        }
    }
    pub const fn get(self) -> u128 {
        self.0
    }
}
impl TryFrom<String> for Ns {
    type Error = Invalid;
    fn try_from(value: String) -> Result<Self, Invalid> {
        if value.is_empty()
            || value.len() > 30
            || !value.bytes().all(|b| b.is_ascii_digit())
            || (value.len() > 1 && value.starts_with('0'))
        {
            return Err(Invalid("Ns"));
        }
        Self::new(value.parse().map_err(|_| Invalid("Ns"))?)
    }
}
impl From<Ns> for String {
    fn from(value: Ns) -> Self {
        value.0.to_string()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "u64", into = "u64")]
pub struct UInt(u64);
impl UInt {
    pub const MAX: u64 = 9_007_199_254_740_991;
    pub fn new(value: u64) -> Result<Self, Invalid> {
        if value <= Self::MAX {
            Ok(Self(value))
        } else {
            Err(Invalid("UInt"))
        }
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}
impl TryFrom<u64> for UInt {
    type Error = Invalid;
    fn try_from(value: u64) -> Result<Self, Invalid> {
        Self::new(value)
    }
}
impl From<UInt> for u64 {
    fn from(value: UInt) -> Self {
        value.0
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct Int(i64);
impl Int {
    pub fn new(value: i64) -> Result<Self, Invalid> {
        if value.unsigned_abs() <= UInt::MAX {
            Ok(Self(value))
        } else {
            Err(Invalid("Int"))
        }
    }
    pub const fn get(self) -> i64 {
        self.0
    }
}
impl TryFrom<i64> for Int {
    type Error = Invalid;
    fn try_from(value: i64) -> Result<Self, Invalid> {
        Self::new(value)
    }
}
impl From<Int> for i64 {
    fn from(value: Int) -> Self {
        value.0
    }
}

pub(crate) fn required_option<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::deserialize(d)
}

/// Case catalog description. A caller assigns the per-run case and fixture IDs
/// when building the immutable `PlanCase` before execution.
#[derive(Clone, Copy, Debug)]
pub struct CaseSpec {
    pub row: Row,
    pub variant: &'static str,
    pub population: &'static str,
    pub class: CaseClass,
    pub expected_fault_kinds: &'static [FaultKind],
}

pub struct CaseContext<'a> {
    pub manifest: &'a Manifest,
    pub case: &'a PlanCase,
    pub client: &'a super::client::LifecycleClient,
    pub evidence: &'a super::evidence::EvidenceSink,
}

#[derive(Clone, Debug)]
pub struct OperationResult {
    pub sample: Sample,
    pub faults: Vec<Fault>,
    pub reconciliation: Vec<Reconcile>,
}

impl CaseContext<'_> {
    pub fn observe(&self) -> super::evidence::Result<OperationResult> {
        self.client.import_case(self)
    }
}
