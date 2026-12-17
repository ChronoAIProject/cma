use crate::descriptor::{valid_name, Descriptor};
use serde::Serialize;
use std::time::Duration;
use url::Url;

mod sealed {
    pub trait Sealed {}
}

/// The shared registry admits only the reviewed primitive projections.
///
/// ```compile_fail
/// use cma_effective_config::{ReadPhase, Scope, Setting};
/// static LOOSE: Setting<String> = Setting::public_string("LOOSE", Scope::Serve, ReadPhase::Startup);
/// ```
pub trait PublicProjection: sealed::Sealed {
    #[doc(hidden)]
    fn project(self) -> Option<PublicValue>;
}

#[derive(PartialEq, Serialize)]
#[serde(untagged)]
pub enum PublicValue {
    Null,
    Boolean(bool),
    Text(String),
    List(Vec<String>),
}

macro_rules! projection {
    ($ty:ty, $project:expr) => {
        impl sealed::Sealed for $ty {}
        impl PublicProjection for $ty {
            fn project(self) -> Option<PublicValue> {
                ($project)(self)
            }
        }
    };
}

projection!(bool, |value| Some(PublicValue::Boolean(value)));
projection!(i64, |value: i64| Some(PublicValue::Text(value.to_string())));
projection!(u64, |value: u64| Some(PublicValue::Text(value.to_string())));
projection!(Duration, |value: Duration| Some(PublicValue::Text(
    value.as_nanos().to_string()
)));
projection!(f32, |value: f32| value
    .is_finite()
    .then(|| PublicValue::Text(format!("{:08x}", value.to_bits()))));
projection!(f64, |value: f64| value
    .is_finite()
    .then(|| PublicValue::Text(format!("{:016x}", value.to_bits()))));

impl<T: PublicProjection> sealed::Sealed for Option<T> {}
impl<T: PublicProjection> PublicProjection for Option<T> {
    fn project(self) -> Option<PublicValue> {
        match self {
            None => Some(PublicValue::Null),
            Some(value) => value.project(),
        }
    }
}

pub(crate) fn label(descriptor: &Descriptor, index: usize) -> Option<PublicValue> {
    let value = descriptor.labels.get(index)?;
    (valid_name(value) && value.len() <= 32).then(|| PublicValue::Text((*value).into()))
}

pub(crate) const MAX_ORIGIN: usize = 255;
pub(crate) const MAX_ORIGINS: usize = 8;

fn checked_origin(text: &str) -> Option<String> {
    if text.len() > MAX_ORIGIN
        || !text.is_ascii()
        || text
            .bytes()
            .any(|c| c.is_ascii_control() || c.is_ascii_whitespace() || b"@?#%\\\"".contains(&c))
    {
        return None;
    }
    let (_, input_authority) = text.split_once("://")?;
    if input_authority.is_empty() || input_authority.starts_with('/') {
        return None;
    }
    // Check the original path too. The URL parser normalizes dot segments.
    if input_authority
        .split_once('/')
        .is_some_and(|(_, path)| !path.is_empty())
    {
        return None;
    }
    let parsed = Url::parse(text).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.has_host()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path() != "/"
        || parsed.as_str().len() > MAX_ORIGIN
    {
        return None;
    }
    // Preserve the approved representation supplied by the parser, including an
    // explicit port or trailing slash, so the snapshot describes its actual value.
    Some(text.into())
}

pub(crate) fn origin(text: &str) -> Option<PublicValue> {
    checked_origin(text).map(PublicValue::Text)
}

pub(crate) fn origins(values: &[impl AsRef<str>]) -> Option<PublicValue> {
    if values.len() > MAX_ORIGINS {
        return None;
    }
    values
        .iter()
        .map(|value| checked_origin(value.as_ref()))
        .collect::<Option<_>>()
        .map(PublicValue::List)
}
