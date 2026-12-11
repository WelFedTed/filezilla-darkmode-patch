//! Compatibility list: which FileZilla versions the add-on has been tested
//! against. A copy is embedded at build time; the patcher may also load a
//! newer copy fetched from the repository at runtime.

use serde::Deserialize;

/// The compatibility list shipped in the repository, embedded into the binary.
pub const EMBEDDED: &str = include_str!("../../../compatibility.json");

// Every field of the file format is modelled, even ones the patcher only
// carries along for now.
#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct CompatList {
    #[serde(default)]
    pub schema: u32,
    #[serde(default)]
    pub updated: String,
    #[serde(default)]
    pub tested: Vec<TestedVersion>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct TestedVersion {
    pub version: String,
    #[serde(default)]
    pub wx: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub notes: String,
}

/// How a detected FileZilla version relates to the compatibility list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Compat {
    /// Listed and known to work.
    Ok,
    /// Listed, but with a non-"ok" status (e.g. known issues).
    Known(String),
    /// Not present in the list — untested.
    Untested,
}

impl CompatList {
    /// Parse a compatibility list from JSON text.
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// The list embedded at build time.
    pub fn embedded() -> Self {
        // The embedded copy is our own file, so a parse failure is a build bug.
        Self::parse(EMBEDDED).expect("embedded compatibility.json is valid")
    }

    /// Classify a FileZilla version string (e.g. "3.72.1") against the list.
    pub fn classify(&self, version: &str) -> Compat {
        let v = version.trim();
        match self.tested.iter().find(|t| t.version == v) {
            None => Compat::Untested,
            Some(t) if t.status.eq_ignore_ascii_case("ok") => Compat::Ok,
            Some(t) => Compat::Known(if t.notes.is_empty() {
                t.status.clone()
            } else {
                format!("{}: {}", t.status, t.notes)
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_parses_and_lists_baseline() {
        let list = CompatList::embedded();
        assert!(list.schema >= 1);
        assert_eq!(list.classify("3.72.1"), Compat::Ok);
    }

    #[test]
    fn unknown_version_is_untested() {
        let list = CompatList::embedded();
        assert_eq!(list.classify("9.9.9"), Compat::Untested);
    }
}
