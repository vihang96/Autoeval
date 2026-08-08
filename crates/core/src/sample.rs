//! The eval set — `docs/CONTRACTS.md` §1.
//!
//! `input`, `output` and `reference` are opaque JSON and stay that way: core stores them and
//! hands them to the prompt renderer, and never inspects their structure. That is the single
//! rule that lets a new domain be a new JSONL file rather than a core change — an agent trace
//! is just an `output` that happens to contain a list of steps.

use crate::criteria::{Criterion, check_unique_ids};
use crate::error::{Error, ErrorKind, Location, Result};
use crate::split::Split;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Flat `string -> string`. Flat because every report slice comes from here, and overlapping
/// slices would stop summing to `n` (`CONTRACTS.md` §1).
pub type Tags = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    pub kind: String,
    /// Relative to the dataset file. Loaded at call time, never stored inline.
    pub path: String,
    pub media_type: String,
}

/// One row of the eval set.
///
/// `deny_unknown_fields` throughout: these files are written by hand, so a `tag:` that should
/// have been `tags:` is a typo to report, not a field to ignore.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    /// Stable and unique. Verdicts and annotations join on it, so changing one orphans history.
    pub id: String,
    /// What the system under test received.
    pub input: Json,
    /// What it produced — the thing being judged.
    pub output: Json,
    /// Gold/expected, for reference-based judging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<Json>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Tags::is_empty")]
    pub tags: Tags,
    /// Per-sample rubric. Absent means "use the judge's pool".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criteria: Option<Vec<Criterion>>,
    #[serde(default)]
    pub split: Split,
}

impl Sample {
    fn validate(&self, at: &Location) -> Result<()> {
        if self.id.trim().is_empty() {
            return Err(Error::invalid(at.clone(), "`id` must not be empty"));
        }
        if let Some(criteria) = &self.criteria {
            if criteria.is_empty() {
                return Err(Error::invalid(
                    at.clone(),
                    format!(
                        "sample `{}` declares an empty `criteria` list; omit the field to use \
                         the judge's pool",
                        self.id
                    ),
                ));
            }
            for c in criteria {
                c.validate(at)?;
            }
            check_unique_ids(criteria, at)?;
        }
        Ok(())
    }
}

/// A loaded eval set, with the identity a run records against it.
#[derive(Debug, Clone)]
pub struct Dataset {
    pub path: PathBuf,
    pub samples: Vec<Sample>,
    /// Content hash — the JSONL bytes **plus every `$ref`-ed file's bytes**, in resolution
    /// order. Folding in the referenced files is what stops a swapped trace from leaving the
    /// hash unchanged while a report claims to describe the old data.
    pub identity: String,
}

impl Dataset {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
        let dir = path.parent().unwrap_or(Path::new("."));

        let mut hasher = Sha256::new();
        hasher.update(text.as_bytes());

        let mut samples: Vec<Sample> = Vec::new();
        let mut first_seen: BTreeMap<String, usize> = BTreeMap::new();

        for (i, line) in text.lines().enumerate() {
            let at = Location::line(path, i + 1);
            if line.trim().is_empty() {
                continue;
            }

            let mut raw: Json = serde_json::from_str(line)
                .map_err(|e| Error::new(at.clone(), ErrorKind::Json(e)))?;
            resolve_refs(&mut raw, dir, &mut hasher, &at)?;

            let sample: Sample = serde_json::from_value(raw)
                .map_err(|e| Error::new(at.clone(), ErrorKind::Json(e)))?;
            sample.validate(&at)?;

            if let Some(prev) = first_seen.insert(sample.id.clone(), i + 1) {
                return Err(Error::invalid(
                    at,
                    format!(
                        "duplicate id `{}`, first seen on line {prev}; ids are the join key for \
                         verdicts and annotations, so they must be unique",
                        sample.id
                    ),
                ));
            }
            samples.push(sample);
        }

        if samples.is_empty() {
            return Err(Error::invalid(
                Location::file(path),
                "no samples found; an eval set needs at least one",
            ));
        }

        Ok(Self {
            path: path.to_path_buf(),
            samples,
            identity: format!("{:x}", hasher.finalize()),
        })
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn in_split(&self, split: Split) -> impl Iterator<Item = &Sample> {
        self.samples.iter().filter(move |s| s.split == split)
    }

    /// Distinct values per tag key, in sorted order. The slice table a report can offer, and
    /// the thing that makes a typo visible as its own row at `n = 1`.
    pub fn tag_values(&self) -> BTreeMap<&str, BTreeSet<&str>> {
        let mut out: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for s in &self.samples {
            for (k, v) in &s.tags {
                out.entry(k).or_default().insert(v);
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// $ref
// ---------------------------------------------------------------------------------------------

const REF: &str = "$ref";

/// Replace `{"$ref": "..."}` objects inside `input` / `output` / `reference` with file contents.
///
/// Only those three subtrees, so `{"$ref": ...}` can never stand in for a whole sample or for
/// its `id`.
fn resolve_refs(raw: &mut Json, dir: &Path, hasher: &mut Sha256, at: &Location) -> Result<()> {
    let Some(obj) = raw.as_object_mut() else {
        return Err(Error::invalid(
            at.clone(),
            "each line must be a JSON object",
        ));
    };
    for key in ["input", "output", "reference"] {
        if let Some(v) = obj.get_mut(key) {
            substitute(v, dir, hasher, at)?;
        }
    }
    Ok(())
}

fn substitute(value: &mut Json, dir: &Path, hasher: &mut Sha256, at: &Location) -> Result<()> {
    match value {
        Json::Object(map) if map.contains_key(REF) => {
            if map.len() > 1 {
                let extra: Vec<_> = map.keys().filter(|k| *k != REF).cloned().collect();
                return Err(Error::invalid(
                    at.clone(),
                    format!(
                        "`{REF}` must be an object's only key, but it sits alongside {}; \
                         merging would let a data key silently change meaning",
                        extra.join(", ")
                    ),
                ));
            }
            let rel = map[REF].as_str().ok_or_else(|| {
                Error::invalid(at.clone(), format!("`{REF}` must be a string path"))
            })?;
            // Loaded content is data, not another manifest — deliberately not re-walked, which
            // is what makes resolution terminate.
            *value = load_ref(rel, dir, hasher, at)?;
            Ok(())
        }
        Json::Object(map) => map
            .values_mut()
            .try_for_each(|v| substitute(v, dir, hasher, at)),
        Json::Array(items) => items
            .iter_mut()
            .try_for_each(|v| substitute(v, dir, hasher, at)),
        _ => Ok(()),
    }
}

fn load_ref(rel: &str, dir: &Path, hasher: &mut Sha256, at: &Location) -> Result<Json> {
    let rel_path = Path::new(rel);
    // A dataset is a thing you are handed by someone else.
    if rel_path.is_absolute() || rel_path.components().any(|c| c.as_os_str() == "..") {
        return Err(Error::invalid(
            at.clone(),
            format!("`{REF}` path `{rel}` must be relative to the dataset and stay inside it"),
        ));
    }
    let full = dir.join(rel_path);
    let bytes = std::fs::read(&full).map_err(|e| {
        Error::invalid(
            at.clone(),
            format!("`{REF}` path `{rel}` could not be read ({e})"),
        )
    })?;
    hasher.update(&bytes);
    serde_json::from_slice(&bytes).map_err(|e| {
        Error::invalid(
            at.clone(),
            format!("`{REF}` target `{rel}` is not valid JSON: {e}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A scratch dataset directory. Test-only, so a leaked temp dir on panic is acceptable.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("autoeval-test-{name}"));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }

        fn write(&self, name: &str, body: &str) -> PathBuf {
            let p = self.0.join(name);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&p, body).unwrap();
            p
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const TWO: &str = r#"{"id":"a","input":{"q":"1"},"output":{"r":"x"},"tags":{"lang":"hi"}}
{"id":"b","input":{"q":"2"},"output":{"r":"y"},"split":"train","tags":{"lang":"en"}}"#;

    fn err(d: &Dir, body: &str) -> String {
        Dataset::load(d.write("d.jsonl", body))
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn loads_samples_and_defaults_split_to_test() {
        let d = Dir::new("basic");
        let ds = Dataset::load(d.write("d.jsonl", TWO)).unwrap();
        assert_eq!(ds.len(), 2);
        assert_eq!(ds.samples[0].split, Split::Test);
        assert_eq!(ds.samples[1].split, Split::Train);
        assert_eq!(ds.in_split(Split::Test).count(), 1);
    }

    #[test]
    fn blank_lines_are_skipped_rather_than_failing() {
        let d = Dir::new("blank");
        let body = format!("\n{TWO}\n\n");
        assert_eq!(Dataset::load(d.write("d.jsonl", &body)).unwrap().len(), 2);
    }

    #[test]
    fn tag_values_group_for_the_slice_table() {
        let d = Dir::new("tags");
        let ds = Dataset::load(d.write("d.jsonl", TWO)).unwrap();
        let tv = ds.tag_values();
        assert_eq!(tv["lang"].iter().copied().collect::<Vec<_>>(), ["en", "hi"]);
    }

    #[test]
    fn a_bad_line_is_reported_with_its_line_number() {
        let d = Dir::new("badline");
        let e = err(&d, "{\"id\":\"a\",\"input\":{},\"output\":{}}\nnot json\n");
        assert!(e.contains("d.jsonl:2"), "{e}");
        assert!(e.contains("invalid JSON"), "{e}");
    }

    /// Hand-written files make typos the common failure, so unknown fields are errors.
    #[test]
    fn a_misspelled_field_is_caught_rather_than_ignored() {
        let d = Dir::new("typo");
        let e = err(
            &d,
            r#"{"id":"a","input":{},"output":{},"tag":{"lang":"hi"}}"#,
        );
        assert!(e.contains("d.jsonl:1"), "{e}");
        assert!(e.contains("tag"), "{e}");
    }

    #[test]
    fn duplicate_ids_name_both_lines() {
        let d = Dir::new("dupe");
        let one = r#"{"id":"a","input":{},"output":{}}"#;
        let e = err(&d, &format!("{one}\n{one}\n"));
        assert!(e.contains("d.jsonl:2"), "{e}");
        assert!(e.contains("duplicate id `a`, first seen on line 1"), "{e}");
    }

    #[test]
    fn an_empty_dataset_is_an_error_not_an_empty_report() {
        let d = Dir::new("empty");
        assert!(err(&d, "\n\n").contains("no samples found"));
    }

    #[test]
    fn ref_is_substituted_in_place() {
        let d = Dir::new("ref");
        d.write("traces/t.json", r#"{"steps":[{"tool":"search"}]}"#);
        let ds = Dataset::load(d.write(
            "d.jsonl",
            r#"{"id":"a","input":{},"output":{"$ref":"traces/t.json"}}"#,
        ))
        .unwrap();
        assert_eq!(ds.samples[0].output, json!({"steps": [{"tool": "search"}]}));
    }

    #[test]
    fn ref_resolves_when_nested_inside_a_larger_object() {
        let d = Dir::new("refnested");
        d.write("t.json", "[1,2,3]");
        let ds = Dataset::load(d.write(
            "d.jsonl",
            r#"{"id":"a","input":{},"output":{"steps":{"$ref":"t.json"},"answer":"ok"}}"#,
        ))
        .unwrap();
        assert_eq!(ds.samples[0].output["steps"], json!([1, 2, 3]));
        assert_eq!(ds.samples[0].output["answer"], "ok");
    }

    #[test]
    fn ref_alongside_other_keys_is_an_error_rather_than_a_merge() {
        let d = Dir::new("refmerge");
        d.write("t.json", "{}");
        let e = err(
            &d,
            r#"{"id":"a","input":{},"output":{"$ref":"t.json","note":"hi"}}"#,
        );
        assert!(e.contains("only key"), "{e}");
        assert!(e.contains("note"), "{e}");
    }

    #[test]
    fn ref_may_not_escape_the_dataset_directory() {
        let d = Dir::new("refescape");
        for bad in ["../secrets.json", "/etc/passwd"] {
            let line = format!(r#"{{"id":"a","input":{{}},"output":{{"$ref":"{bad}"}}}}"#);
            let e = err(&d, &line);
            assert!(e.contains("stay inside it"), "{bad}: {e}");
        }
    }

    #[test]
    fn a_missing_ref_target_names_the_path() {
        let d = Dir::new("refmissing");
        let e = err(&d, r#"{"id":"a","input":{},"output":{"$ref":"gone.json"}}"#);
        assert!(e.contains("`gone.json` could not be read"), "{e}");
    }

    /// Not recursive: a referenced file is data. Its own `$ref`-looking keys survive verbatim,
    /// which is what makes resolution terminate.
    #[test]
    fn refs_inside_a_referenced_file_are_left_alone() {
        let d = Dir::new("refrecur");
        d.write("outer.json", r#"{"nested":{"$ref":"inner.json"}}"#);
        d.write("inner.json", r#"{"deep":true}"#);
        let ds = Dataset::load(d.write(
            "d.jsonl",
            r#"{"id":"a","input":{},"output":{"$ref":"outer.json"}}"#,
        ))
        .unwrap();
        assert_eq!(ds.samples[0].output["nested"]["$ref"], "inner.json");
    }

    /// The decision that makes `$ref` safe: swapping a trace must change dataset identity.
    #[test]
    fn identity_covers_referenced_files_not_just_the_jsonl() {
        let d = Dir::new("refhash");
        let line = r#"{"id":"a","input":{},"output":{"$ref":"t.json"}}"#;
        d.write("t.json", r#"{"steps":[1]}"#);
        let before = Dataset::load(d.write("d.jsonl", line)).unwrap().identity;

        d.write("t.json", r#"{"steps":[2]}"#);
        let after = Dataset::load(d.write("d.jsonl", line)).unwrap().identity;

        assert_ne!(before, after, "swapping a trace must change identity");
    }

    #[test]
    fn identity_is_stable_across_reloads_of_unchanged_data() {
        let d = Dir::new("stablehash");
        let p = d.write("d.jsonl", TWO);
        assert_eq!(
            Dataset::load(&p).unwrap().identity,
            Dataset::load(&p).unwrap().identity
        );
    }

    #[test]
    fn per_sample_criteria_are_validated_too() {
        let d = Dir::new("samplecrit");
        let e = err(
            &d,
            r#"{"id":"a","input":{},"output":{},"criteria":[{"id":"c1","text":"ok","target":"output","type":"enum","values":["x"]}]}"#,
        );
        assert!(e.contains("at least 2 `values`"), "{e}");
    }

    #[test]
    fn an_empty_criteria_list_says_to_omit_the_field() {
        let d = Dir::new("emptycrit");
        let e = err(&d, r#"{"id":"a","input":{},"output":{},"criteria":[]}"#);
        assert!(e.contains("omit the field"), "{e}");
    }
}
