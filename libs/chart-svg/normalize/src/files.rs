//! The project seam: the engine reads no disk and no env, a host supplies files synchronously
//! (decision D-11): `ProjectFiles { read, list }` is synchronous. An async host prefetches the
//! closure [`refs`] (`refs(text)`) names into a [`MemoryFiles`].

use board_model::board::theme::is_built_in;
use project::ProjectPath;
use serde::Deserialize;
use std::collections::BTreeMap;
use yaml::{Kind, Value};

/// The host failed to answer: a permission error, an I/O failure, text that is not UTF-8. A file
/// that is simply not there is not an error (`read` is `Ok(None)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError {
    pub path: String,
    pub reason: String,
    /// The operation a recorded project holds no answer to ([`RecordedFiles`]), when that is why the host failed.
    not_recorded: Option<&'static str>,
}

impl ReadError {
    pub fn new(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            reason: reason.into(),
            not_recorded: None,
        }
    }

    /// A recorded project has no answer to `operation` (`read`, `list` or `exists`) on `path`.
    pub fn not_recorded(path: impl Into<String>, operation: &'static str) -> Self {
        let path = path.into();
        Self {
            reason: format!("the recorded project holds no answer to {operation}"),
            path,
            not_recorded: Some(operation),
        }
    }

    pub(crate) fn diagnostic(&self) -> diagnostic::Diagnostic {
        match self.not_recorded {
            Some(operation) => diagnostic::diag::err_project_file_not_recorded(operation, self.path.as_str()),
            None => diagnostic::diag::err_project_file_unreadable(self.path.as_str(), self.reason.as_str()),
        }
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "could not read {}: {}", self.path, self.reason)
    }
}

impl std::error::Error for ReadError {}

pub trait ProjectFiles {
    /// The text of a file: `Ok(None)` when it does not exist, an error when it does but cannot be
    /// read.
    fn read(&self, path: &ProjectPath) -> Result<Option<String>, ReadError>;
    /// The files directly under `dir` (`""` is the project root).
    fn list(&self, dir: &str) -> Result<Vec<ProjectPath>, ReadError>;
    /// Whether anything is at `path`, as Python's `Project.exists` says: a file of any content (a
    /// data file such as `d.parquet` is not UTF-8 text, so `read` cannot answer for it) or a
    /// directory. A host on a case-insensitive file system answers case-insensitively, as Python
    /// does there; a host that prefetches must too, or `D.csv` beside `sub/d.csv` is missed as
    /// ambiguous. Symlinks are followed: a dangling link is absent, a link to a directory is
    /// present.
    fn exists(&self, path: &ProjectPath) -> Result<bool, ReadError>;
    /// Whether the board compiled against these files sits at a project location. A board that
    /// does not (Python's `compile(yaml)` with no `base_dir`) has no file name in its findings
    /// and anchors no relative reference.
    fn located(&self) -> bool {
        true
    }
    /// The directory a board with no project location (`located` false) resolves its relative
    /// references from, when the host names one: Python's `compile(yaml, base_dir=...)`. `None`
    /// anchors nothing.
    fn anchor(&self) -> Option<&str> {
        None
    }
}

/// An in-memory project: what a host prefetches into, and what tests build.
#[derive(Debug, Default, Clone)]
pub struct MemoryFiles(BTreeMap<ProjectPath, String>);

impl MemoryFiles {
    pub fn insert(&mut self, path: ProjectPath, text: String) {
        self.0.insert(path, text);
    }
}

impl ProjectFiles for MemoryFiles {
    fn read(&self, path: &ProjectPath) -> Result<Option<String>, ReadError> {
        Ok(self.0.get(path).cloned())
    }
    fn exists(&self, path: &ProjectPath) -> Result<bool, ReadError> {
        let below = format!("{path}/");
        Ok(self.0.contains_key(path) || self.0.keys().any(|p| p.as_str().starts_with(&below)))
    }
    fn list(&self, dir: &str) -> Result<Vec<ProjectPath>, ReadError> {
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{}/", dir.trim_end_matches('/'))
        };
        Ok(self
            .0
            .keys()
            .filter(|p| {
                p.as_str()
                    .strip_prefix(&prefix)
                    .is_some_and(|rest| !rest.contains('/'))
            })
            .cloned()
            .collect())
    }
}

/// A project as a host recorded it, the answers a compile asks of [`ProjectFiles`]: a host without the project's files (the browser)
/// compiles over what the server read for the same compile. An answer the record does not hold is the refusal
/// `ERR-PROJECT-FILE-NOT-RECORDED`, never a guess: the board reaches a file it did not when the record was made.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RecordedFiles {
    /// The text of each file the compile read, by project path.
    pub files: BTreeMap<String, String>,
    /// The paths it read that are not there.
    pub absent: Vec<String>,
    /// The paths directly under each directory it listed (`""` is the project root).
    pub lists: BTreeMap<String, Vec<String>>,
    /// Whether anything is at each path it asked about.
    pub exists: BTreeMap<String, bool>,
}

impl ProjectFiles for RecordedFiles {
    fn read(&self, path: &ProjectPath) -> Result<Option<String>, ReadError> {
        if let Some(text) = self.files.get(path.as_str()) {
            Ok(Some(text.clone()))
        } else if self.absent.iter().any(|absent| absent == path.as_str()) {
            Ok(None)
        } else {
            Err(ReadError::not_recorded(path.as_str(), "read"))
        }
    }
    fn exists(&self, path: &ProjectPath) -> Result<bool, ReadError> {
        self.exists.get(path.as_str()).copied().ok_or_else(|| ReadError::not_recorded(path.as_str(), "exists"))
    }
    fn list(&self, dir: &str) -> Result<Vec<ProjectPath>, ReadError> {
        let names = self.lists.get(dir).ok_or_else(|| ReadError::not_recorded(dir, "list"))?;
        names.iter().map(|name| ProjectPath::try_from(name.as_str()).map_err(|e| ReadError::new(dir, e.to_string()))).collect()
    }
}

/// A file a board's text names, for a host to fetch before compiling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ref {
    /// An `extends:` entry that is not a built-in theme: a relative path or a board name.
    Extends(String),
}

/// The refs of a board's text, in authored order. Text that does not parse names none: compiling
/// it reports why.
pub fn refs(text: &str) -> Vec<Ref> {
    let Ok(node) = yaml::parse_node(text) else {
        return Vec::new();
    };
    let Kind::Map(map) = &node.kind else {
        return Vec::new();
    };
    let Some(entry) = map.get("extends") else {
        return Vec::new();
    };
    let names: Vec<&str> = match &entry.value.kind {
        Kind::Scalar(Value::Str(s)) => vec![s.as_str()],
        Kind::Seq(items) => items
            .iter()
            .filter_map(|n| match &n.kind {
                Kind::Scalar(Value::Str(s)) => Some(s.as_str()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    names
        .into_iter()
        .filter(|n| is_path_ref(n) || !is_built_in(n))
        .map(|n| Ref::Extends(n.to_string()))
        .collect()
}

/// `merge.is_path_ref`: a `/` or a `.yaml` / `.yml` suffix.
pub fn is_path_ref(entry: &str) -> bool {
    entry.contains('/') || entry.ends_with(".yaml") || entry.ends_with(".yml")
}
