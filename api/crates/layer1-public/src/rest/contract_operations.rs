use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;

const METHODS: [&str; 8] = [
    "get", "post", "put", "patch", "delete", "head", "options", "trace",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Operation {
    version: u32,
    pub method: String,
    pub path: String,
    pub classification: Classification,
    pub source: String,
    pub required_problems: BTreeSet<String>,
    #[serde(default)]
    pub required_response_headers: BTreeMap<u16, BTreeMap<String, String>>,
    #[serde(default)]
    pub required_protocol_failures: BTreeSet<String>,
    pub opaque_protocol_failures: Option<String>,
    pub unsupported_success: Option<String>,
    #[serde(default)]
    pub non_problem_statuses: BTreeMap<u16, String>,
    #[serde(default)]
    pub unreachable_problems: BTreeMap<String, String>,
    #[serde(default)]
    pub unreachable_protocol_failures: BTreeMap<String, String>,
    documentation: Option<Documentation>,
    pub isolation: Option<Isolation>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Classification {
    Openapi,
    SupplementalAuth,
    SupplementalAsset,
    LegacyGateway,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Documentation {
    section: String,
    cells: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Isolation {
    pub positive: String,
    pub negative: String,
    pub proof: String,
}

type Operations = BTreeMap<String, Operation>;

pub(super) fn operations() -> &'static Operations {
    static OPERATIONS: OnceLock<Operations> = OnceLock::new();
    OPERATIONS.get_or_init(|| {
        read_operations(&fixtures().join("public-contract-operations"))
            .unwrap_or_else(|error| panic!("{error}"))
    })
}

fn fixtures() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures"))
}

fn read_operations(directory: &Path) -> Result<Operations, String> {
    let read_error = |error| format!("{}: {error}", directory.display());
    let mut files = std::fs::read_dir(directory)
        .map_err(read_error)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(read_error)?;
    files.sort();

    let mut operations = Operations::new();
    for file in files {
        let name = file.file_name().and_then(|name| name.to_str());
        if name == Some("README.md") {
            continue;
        }
        if file.extension().is_none_or(|ext| ext != "json") {
            return Err(format!(
                "{}: expected an operation JSON file",
                file.display()
            ));
        }
        let raw = std::fs::read_to_string(&file)
            .map_err(|error| format!("{}: {error}", file.display()))?;
        let (key, entry) =
            parse_operation(&raw).map_err(|error| format!("{}: {error}", file.display()))?;
        if operations.contains_key(&key) {
            return Err(format!("{}: duplicate operation {key}", file.display()));
        }
        let expected = file_name(&entry.method, &entry.path);
        if name != Some(expected.as_str()) {
            return Err(format!(
                "{}: operation {key} requires {expected}",
                file.display()
            ));
        }
        operations.insert(key, entry);
    }
    if operations.is_empty() {
        return Err(format!("{}: no operation files", directory.display()));
    }
    Ok(operations)
}

fn parse_operation(raw: &str) -> Result<(String, Operation), String> {
    let entry: Operation = serde_json::from_str(raw).map_err(|error| error.to_string())?;
    let key = format!("{} {}", entry.method, entry.path);
    if entry.version != 1 {
        return Err(format!("{key}: unsupported version"));
    }
    if !METHODS
        .iter()
        .any(|method| method.to_ascii_uppercase() == entry.method)
        || !valid_path(&entry.path)
    {
        return Err(format!("{key}: invalid method or path"));
    }
    if matches!(
        entry.classification,
        Classification::Openapi | Classification::LegacyGateway
    ) && entry.documentation.is_none()
    {
        return Err(format!("{key}: missing documentation"));
    }
    if let Some(documentation) = &entry.documentation {
        let section = &documentation.section;
        let cells = &documentation.cells;
        if section.is_empty()
            || !section
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            || cells.contains(['\r', '\n'])
            || !cells.ends_with('|')
            || cells
                .trim_matches(|c: char| c == '|' || c.is_whitespace())
                .is_empty()
        {
            return Err(format!("{key}: invalid documentation row"));
        }
    }
    Ok((key, entry))
}

fn valid_path(path: &str) -> bool {
    if !path.starts_with('/') || path.contains("//") {
        return false;
    }
    fn literal(part: &str) -> bool {
        part.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~%!$&'()+,;=:@".contains(&byte))
    }
    path.split('/').all(|segment| {
        let mut parts = segment.split('{');
        literal(parts.next().unwrap())
            && parts.all(|part| {
                part.split_once('}').is_some_and(|(parameter, tail)| {
                    !parameter.is_empty()
                        && parameter
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte))
                        && literal(tail)
                })
            })
    })
}

fn file_name(method: &str, path: &str) -> String {
    let mut name = method.to_ascii_lowercase();
    for byte in path.bytes() {
        match byte {
            b'/' => name.push('~'),
            b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => name.push(char::from(byte)),
            _ => write!(name, "%{byte:02x}").unwrap(),
        }
    }
    name.push_str(".json");
    name
}

pub(super) fn exported_openapi(document: &Value) -> BTreeSet<String> {
    document["paths"]
        .as_object()
        .expect("OpenAPI paths object")
        .iter()
        .flat_map(|(path, item)| {
            METHODS.into_iter().filter_map(move |method| {
                item.get(method)
                    .map(|_| format!("{} {path}", method.to_ascii_uppercase()))
            })
        })
        .collect()
}

pub(super) fn declared_openapi(operations: &Operations) -> BTreeSet<String> {
    operations
        .iter()
        .filter(|(_, entry)| entry.classification == Classification::Openapi)
        .map(|(key, _)| key.clone())
        .collect()
}

pub(super) fn check_openapi_coverage(
    exported: &BTreeSet<String>,
    declared: &BTreeSet<String>,
) -> Result<(), String> {
    if exported == declared {
        return Ok(());
    }
    let missing: Vec<_> = exported.difference(declared).collect();
    let extra: Vec<_> = declared.difference(exported).collect();
    Err(format!(
        "OpenAPI operation inventory differs. Missing declarations: {missing:?}. Unexported declarations: {extra:?}"
    ))
}

#[cfg(test)]
#[path = "contract_operations_tests.rs"]
mod tests;
