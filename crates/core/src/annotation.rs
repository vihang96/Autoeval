//! Human annotations and the rater registry — `docs/CONTRACTS.md` §5.
//!
//! An annotation is **deliberately the same shape as a judge verdict**, because that is what
//! makes the two comparable without a translation layer standing between them and the
//! agreement numbers.

use crate::error::{Error, ErrorKind, Location, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One human judgement about one target.
///
/// `value` is bare JSON (`true`, `"correct"`) rather than the tagged storage form; it is checked
/// against the criterion's declared scale at load time in `align`, where the judge is known.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Annotation {
    pub sample_id: String,
    /// Stable id. Reports show "rater 1", so a report can be shared without disclosing who
    /// labelled what (`DESIGN.md` §4).
    pub rater_id: String,
    pub criterion: String,
    pub target: String,
    pub value: Json,
    /// Optional for humans, required for judges — the asymmetry is deliberate: a judge's
    /// rationale is scoring signal, a human's is a courtesy.
    #[serde(default)]
    pub rationale: String,
    /// Required. The adaptive-rubric claim is a time claim (`USE-CASES.md` §2), and it cannot
    /// be tested after the fact.
    pub elapsed_ms: u64,
    #[serde(default)]
    pub labeled_at: String,
    /// Groups a labelling session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<String>,
}

/// A person who labels. `group` is an analysis dimension, not just routing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rater {
    pub id: String,
    /// `expert` | `non_expert` | anything else. Between-group agreement is a reported result:
    /// it is how you find non-experts agreeing with each other more than experts do.
    #[serde(default)]
    pub group: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub languages: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub domains: Vec<String>,
}

/// A loaded annotation set.
#[derive(Debug, Clone)]
pub struct Annotations {
    pub path: PathBuf,
    pub items: Vec<Annotation>,
}

impl Annotations {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let items = load_jsonl(path, |a: &Annotation, at| {
            if a.sample_id.trim().is_empty() {
                return Err(Error::invalid(at.clone(), "`sample_id` must not be empty"));
            }
            if a.rater_id.trim().is_empty() {
                return Err(Error::invalid(at.clone(), "`rater_id` must not be empty"));
            }
            Ok(())
        })?;
        if items.is_empty() {
            return Err(Error::invalid(
                Location::file(path),
                "no annotations found; the file is empty",
            ));
        }
        Ok(Self {
            path: path.to_path_buf(),
            items,
        })
    }

    pub fn raters(&self) -> BTreeSet<&str> {
        self.items.iter().map(|a| a.rater_id.as_str()).collect()
    }

    /// How many `(sample, criterion, target)` cells more than one rater labelled.
    ///
    /// This is the number `align` refuses to report without (`DESIGN.md` §8, invariant 3):
    /// with no overlap there is no human ceiling, and without a ceiling every other number is
    /// uninterpretable rather than merely imprecise.
    pub fn overlapping_cells(&self) -> usize {
        let mut seen: BTreeMap<(&str, &str, &str), BTreeSet<&str>> = BTreeMap::new();
        for a in &self.items {
            seen.entry((&a.sample_id, &a.criterion, &a.target))
                .or_default()
                .insert(&a.rater_id);
        }
        seen.values().filter(|r| r.len() > 1).count()
    }

    pub fn cells(&self) -> usize {
        self.items
            .iter()
            .map(|a| (&a.sample_id, &a.criterion, &a.target))
            .collect::<BTreeSet<_>>()
            .len()
    }
}

/// The rater registry, `raters.jsonl`. Optional — absent means every rater is ungrouped.
#[derive(Debug, Clone, Default)]
pub struct Raters(pub BTreeMap<String, Rater>);

impl Raters {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let items = load_jsonl(path, |r: &Rater, at| {
            if r.id.trim().is_empty() {
                Err(Error::invalid(at.clone(), "`id` must not be empty"))
            } else {
                Ok(())
            }
        })?;
        Ok(Self(items.into_iter().map(|r| (r.id.clone(), r)).collect()))
    }

    pub fn group_of(&self, id: &str) -> Option<&str> {
        self.0
            .get(id)
            .map(|r| r.group.as_str())
            .filter(|g| !g.is_empty())
    }
}

fn load_jsonl<T: serde::de::DeserializeOwned>(
    path: &Path,
    check: impl Fn(&T, &Location) -> Result<()>,
) -> Result<Vec<T>> {
    let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let at = Location::line(path, i + 1);
        let item: T =
            serde_json::from_str(line).map_err(|e| Error::new(at.clone(), ErrorKind::Json(e)))?;
        check(&item, &at)?;
        out.push(item);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(n: &str) -> Self {
            let p = std::env::temp_dir().join(format!("autoeval-ann-{n}"));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn write(&self, name: &str, body: &str) -> PathBuf {
            let p = self.0.join(name);
            std::fs::write(&p, body).unwrap();
            p
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn ann(sample: &str, rater: &str) -> String {
        format!(
            r#"{{"sample_id":"{sample}","rater_id":"{rater}","criterion":"queue","target":"output.label","value":"billing","elapsed_ms":5000}}"#
        )
    }

    #[test]
    fn loads_and_reports_its_raters() {
        let d = Dir::new("basic");
        let body = format!("{}\n{}\n", ann("t-1", "u_a"), ann("t-2", "u_b"));
        let a = Annotations::load(d.write("a.jsonl", &body)).unwrap();
        assert_eq!(a.items.len(), 2);
        assert_eq!(a.raters().into_iter().collect::<Vec<_>>(), ["u_a", "u_b"]);
    }

    /// Overlap counts cells labelled more than once, not rows and not samples — it is the
    /// quantity the human ceiling is computed from.
    #[test]
    fn overlap_counts_doubly_labelled_cells() {
        let d = Dir::new("overlap");
        let body = format!(
            "{}\n{}\n{}\n",
            ann("t-1", "u_a"),
            ann("t-1", "u_b"), // same cell, two raters — overlapping
            ann("t-2", "u_a")  // only one rater
        );
        let a = Annotations::load(d.write("a.jsonl", &body)).unwrap();
        assert_eq!(a.cells(), 2);
        assert_eq!(a.overlapping_cells(), 1);
    }

    #[test]
    fn a_single_rater_produces_no_overlap_at_all() {
        let d = Dir::new("single");
        let body = format!("{}\n{}\n", ann("t-1", "u_a"), ann("t-2", "u_a"));
        let a = Annotations::load(d.write("a.jsonl", &body)).unwrap();
        assert_eq!(a.overlapping_cells(), 0);
    }

    #[test]
    fn elapsed_ms_is_required_because_it_cannot_be_recovered_later() {
        let d = Dir::new("elapsed");
        let line = r#"{"sample_id":"t-1","rater_id":"u_a","criterion":"q","target":"output","value":true}"#;
        let e = Annotations::load(d.write("a.jsonl", line))
            .unwrap_err()
            .to_string();
        assert!(e.contains("elapsed_ms"), "{e}");
    }

    #[test]
    fn a_bad_line_is_reported_with_its_number() {
        let d = Dir::new("badline");
        let body = format!("{}\nnot json\n", ann("t-1", "u_a"));
        let e = Annotations::load(d.write("a.jsonl", &body))
            .unwrap_err()
            .to_string();
        assert!(e.contains("a.jsonl:2"), "{e}");
    }

    #[test]
    fn rater_groups_load_and_blank_groups_read_as_absent() {
        let d = Dir::new("raters");
        let body = concat!(
            r#"{"id":"u_a","group":"expert","languages":["hi","en"]}"#,
            "\n",
            r#"{"id":"u_b"}"#,
            "\n"
        );
        let r = Raters::load(d.write("r.jsonl", body)).unwrap();
        assert_eq!(r.group_of("u_a"), Some("expert"));
        assert_eq!(r.group_of("u_b"), None);
        assert_eq!(r.group_of("nobody"), None);
    }
}
