//! Read actual TOML key spans. Cargo supplies the normalized declarations and
//! inherited feature sets, while the local table identifies the precise site.
use super::{Dependency, EdgeKind};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use toml::{Spanned, Value};

type Table = BTreeMap<Spanned<String>, Value>;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Tables {
    dependencies: Table,
    #[serde(alias = "dev_dependencies")]
    dev_dependencies: Table,
    #[serde(alias = "build_dependencies")]
    build_dependencies: Table,
    target: BTreeMap<String, Tables>,
    workspace: Option<Box<Tables>>,
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Key {
    alias: String,
    kind: EdgeKind,
    target: Option<String>,
}

// Cargo normalizes whitespace in cfg expressions.
fn condition(raw: &str) -> String {
    let mut quoted = false;
    raw.chars()
        .filter(|c| {
            if *c == '"' {
                quoted = !quoted;
            }
            quoted || !c.is_whitespace()
        })
        .collect()
}

pub struct Declaration {
    pub line: usize,
    pub literal_dot: bool,
    pub path: Option<PathBuf>,
    package: String,
    optional: bool,
}

pub struct Manifest(BTreeMap<Key, Declaration>);

pub struct Inherited(Table);

impl Inherited {
    pub fn read(root: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
        let parsed: Tables = toml::from_str(&text).map_err(|e| e.to_string())?;
        Ok(Self(parsed.workspace.unwrap_or_default().dependencies))
    }
}

impl Manifest {
    pub fn read(file: &Path, root: &Path, inherited: &Inherited) -> Result<Self, String> {
        let text = fs::read_to_string(file).map_err(|e| e.to_string())?;
        let mut parsed: Tables = toml::from_str(&text).map_err(|e| e.to_string())?;
        let targets = std::mem::take(&mut parsed.target);
        let mut entries = BTreeMap::new();
        for (target, tables) in std::iter::once((None, parsed))
            .chain(targets.into_iter().map(|(t, v)| (Some(condition(&t)), v)))
        {
            for (kind, table) in [
                (EdgeKind::Normal, tables.dependencies),
                (EdgeKind::Dev, tables.dev_dependencies),
                (EdgeKind::Build, tables.build_dependencies),
            ] {
                for (key, value) in table {
                    let line = text
                        .get(..key.span().start)
                        .ok_or("invalid manifest span")?
                        .bytes()
                        .filter(|b| *b == b'\n')
                        .count()
                        + 1;
                    let alias = key.into_inner();
                    let (base, spec) =
                        if value.get("workspace").and_then(Value::as_bool) == Some(true) {
                            (
                                root,
                                inherited.0.get(alias.as_str()).ok_or_else(|| {
                                    format!("missing inherited dependency {alias}")
                                })?,
                            )
                        } else {
                            (file.parent().ok_or("missing package directory")?, &value)
                        };
                    let path = spec
                        .get("path")
                        .and_then(Value::as_str)
                        .map(|path| base.join(path).join("Cargo.toml"));
                    let package = spec
                        .get("package")
                        .and_then(Value::as_str)
                        .unwrap_or(&alias)
                        .to_owned();
                    let literal_dot = value.get("path").and_then(Value::as_str) == Some(".");
                    let optional = value
                        .get("optional")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let key = Key {
                        alias,
                        kind,
                        target: target.clone(),
                    };
                    if entries
                        .insert(
                            key,
                            Declaration {
                                line,
                                literal_dot,
                                path,
                                package,
                                optional,
                            },
                        )
                        .is_some()
                    {
                        return Err(format!("ambiguous dependency at line {line}"));
                    }
                }
            }
        }
        Ok(Self(entries))
    }

    pub fn take(&mut self, dep: &Dependency) -> Result<Declaration, String> {
        let key = Key {
            alias: dep.rename.as_ref().unwrap_or(&dep.name).clone(),
            kind: dep.kind.unwrap_or(EdgeKind::Normal),
            target: dep.target.as_deref().map(condition),
        };
        let declaration = self
            .0
            .remove(&key)
            .ok_or_else(|| format!("missing declaration for {key:?}"))?;
        if declaration.package != dep.name || declaration.optional != dep.optional {
            return Err(format!("manifest and metadata disagree for {key:?}"));
        }
        Ok(declaration)
    }

    pub fn finish(self) -> Result<(), String> {
        if let Some(key) = self.0.keys().next() {
            return Err(format!("declaration missing from Cargo metadata: {key:?}"));
        }
        Ok(())
    }
}
