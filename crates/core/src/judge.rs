//! Judge configuration — `docs/CONTRACTS.md` §6.

use crate::criteria::{Criterion, check_unique_ids};
use crate::error::{Error, ErrorKind, Location, Result, Warning};
use crate::report::Vocabulary;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use strum::{Display, EnumString};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString, Default,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Mode {
    /// Answer every criterion in the pool about the sample.
    #[default]
    Checklist,
    /// Assign one category from a closed set.
    Classify,
}

/// How the criteria a judge answers are chosen for each sample (`CONTRACTS.md` §2).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString, Default,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Filter {
    /// The whole pool, every sample. A fixed rubric is just an all-true filter.
    #[default]
    All,
    /// An LLM picks the relevant subset per sample.
    Judge,
    /// Experts picked the subset ahead of time.
    Human,
    /// The sample carries its own criteria.
    Sample,
}

impl Filter {
    /// The relevance filter itself is v0.2 (`DESIGN.md` §9); `All` and `Sample` need no filter.
    pub fn is_supported_in_v0_1(self) -> bool {
        matches!(self, Self::All | Self::Sample)
    }

    fn takes_a_pool(self) -> bool {
        self != Self::Sample
    }
}

/// How repeats collapse to one verdict.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString, Default,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Vote {
    #[default]
    Majority,
    Unanimous,
    Any,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString, Default,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    /// Default: judging is the quality-critical step and its cost is bounded by dataset size.
    #[default]
    High,
    Xhigh,
    Max,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString, Default,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Method {
    #[default]
    Mean,
    WeightedSum,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString, Default,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Gates {
    #[default]
    None,
    MustNotHaveZeroes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Aggregate {
    pub method: Method,
    pub gates: Gates,
}

fn one() -> u32 {
    1
}

/// The judge as written in TOML, before validation.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    effort: Option<Effort>,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    filter: Filter,
    /// Judge-level on purpose (`CONTRACTS.md` §7): with `vote`, it decides what a single
    /// verdict *is*, so a run-level override would change the judge while the file says
    /// otherwise.
    #[serde(default = "one")]
    repeats: u32,
    #[serde(default)]
    vote: Vote,
    #[serde(default)]
    prompt: Option<PathBuf>,
    #[serde(default)]
    vocabulary: Vocabulary,
    #[serde(default)]
    criteria: Vec<Criterion>,
    #[serde(default)]
    aggregate: Aggregate,
    /// Panels are v0.2. Present only so the file fails with an explanation instead of an
    /// unknown-field error.
    #[serde(default)]
    member: Vec<toml::Value>,
}

#[derive(Debug, Clone)]
pub struct Judge {
    pub id: String,
    pub model: String,
    pub effort: Option<Effort>,
    pub mode: Mode,
    pub filter: Filter,
    pub repeats: u32,
    pub vote: Vote,
    /// Absent means the built-in template for `mode` — starting a judge should not require
    /// writing a prompt file, and the built-in is also the optimizer's seed.
    pub prompt: Option<PathBuf>,
    pub vocabulary: Vocabulary,
    pub criteria: Vec<Criterion>,
    pub aggregate: Aggregate,
    pub path: PathBuf,
    /// Content hash of the judge file plus its prompt, so a change to `repeats` or `vote`
    /// makes this a different judge to the optimizer rather than a better-scoring same one.
    pub identity: String,
}

impl Judge {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let at = Location::file(path);
        let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
        let raw: Raw = toml::from_str(&text)
            .map_err(|e| Error::new(at.clone(), ErrorKind::Toml(Box::new(e))))?;

        let mut hasher = Sha256::new();
        hasher.update(text.as_bytes());

        let dir = path.parent().unwrap_or(Path::new("."));
        if let Some(p) = &raw.prompt {
            let full = dir.join(p);
            let bytes = std::fs::read(&full).map_err(|e| {
                Error::invalid(
                    at.clone(),
                    format!("prompt `{}` could not be read ({e})", p.display()),
                )
            })?;
            hasher.update(&bytes);
        }

        let judge = Self {
            id: raw.id,
            model: raw.model,
            effort: raw.effort,
            mode: raw.mode,
            filter: raw.filter,
            repeats: raw.repeats,
            vote: raw.vote,
            prompt: raw.prompt,
            vocabulary: raw.vocabulary,
            criteria: raw.criteria,
            aggregate: raw.aggregate,
            path: path.to_path_buf(),
            identity: crate::hex(hasher.finalize()),
        };
        judge.validate(&at, !raw.member.is_empty())?;
        Ok(judge)
    }

    fn validate(&self, at: &Location, has_members: bool) -> Result<()> {
        let bad = |m: String| Err(Error::invalid(at.clone(), m));

        if has_members {
            return bad(
                "`[[member]]` describes a judge panel, which is v0.2 (CONTRACTS.md §6). The \
                 shape is fixed so stored verdicts will not need migrating."
                    .into(),
            );
        }
        if self.id.trim().is_empty() {
            return bad("`id` must not be empty".into());
        }
        if self.model.trim().is_empty() {
            return bad("`model` must not be empty".into());
        }
        if self.repeats == 0 {
            return bad("`repeats` must be at least 1".into());
        }

        if self.filter.takes_a_pool() && self.criteria.is_empty() {
            return bad(format!(
                "`filter = \"{}\"` draws from the judge's pool, but no `[[criteria]]` are \
                 declared; use `filter = \"sample\"` if each sample carries its own",
                self.filter
            ));
        }
        if !self.filter.takes_a_pool() && !self.criteria.is_empty() {
            return bad(
                "`filter = \"sample\"` takes criteria from each sample, so the judge's own \
                 `[[criteria]]` would never be used"
                    .into(),
            );
        }

        for c in &self.criteria {
            c.validate(at)?;
        }
        check_unique_ids(&self.criteria, at)
    }

    /// Legal configurations that are almost certainly not what was meant.
    ///
    /// Warnings rather than errors: each of these does exactly what it says, and refusing them
    /// would be the tool overruling its user. Staying silent would be worse.
    pub fn warnings(&self) -> Vec<Warning> {
        let at = Location::file(&self.path);
        let warn = |m: String| Warning::new(at.clone(), m);
        let mut out = Vec::new();

        if self.repeats == 2 && self.vote == Vote::Majority {
            out.push(warn(
                "`repeats = 2` with `vote = \"majority\"` has no majority to take: a split \
                 decision falls back to the first run, so the second only ever detects \
                 instability. Use 3 to break ties, or 1 if you do not need self-agreement."
                    .into(),
            ));
        }
        if self.repeats == 1 {
            out.push(warn(
                "`repeats = 1` measures no self-agreement, so the report cannot show the \
                 judge's stability ceiling — the number every other number is read against."
                    .into(),
            ));
        }
        if !self.filter.is_supported_in_v0_1() {
            out.push(warn(format!(
                "`filter = \"{}\"` needs the relevance filter, which is v0.2",
                self.filter
            )));
        }
        for c in &self.criteria {
            if !c.scale.is_supported_in_v0_1() {
                out.push(warn(format!(
                    "criterion `{}` is `{}`, which needs distance-weighted agreement (v0.2); \
                     it will load and store but not report",
                    c.id, c.scale
                )));
            }
        }
        if self.aggregate.method == Method::WeightedSum
            && self.criteria.iter().all(|c| c.weight == 1.0)
        {
            out.push(warn(
                "`method = \"weighted_sum\"` with every weight at 1 is a plain sum; set \
                 weights or use `mean`"
                    .into(),
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("autoeval-judge-{name}"));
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

    const TRIAGE: &str = r#"
id      = "triage"
model   = "claude-opus-5"
mode    = "classify"
repeats = 3

[vocabulary]
unit    = "ticket"
rater   = "reviewer"
verdict = "category"

[[criteria]]
id     = "category"
text   = "Which queue should this ticket go to?"
target = "output.label"
type   = "enum"
values = ["billing", "technical", "other"]
"#;

    fn load(d: &Dir, body: &str) -> Result<Judge> {
        Judge::load(d.write("j.toml", body))
    }

    fn err(d: &Dir, body: &str) -> String {
        load(d, body).unwrap_err().to_string()
    }

    #[test]
    fn loads_a_judge_and_applies_documented_defaults() {
        let d = Dir::new("basic");
        let j = load(&d, TRIAGE).unwrap();
        assert_eq!(j.id, "triage");
        assert_eq!(j.repeats, 3);
        assert_eq!(j.mode, Mode::Classify);
        assert_eq!(j.filter, Filter::All);
        assert_eq!(j.vote, Vote::Majority);
        assert_eq!(j.effort, None, "unset means the backend decides");
        assert_eq!(j.vocabulary.unit, "ticket");
        assert_eq!(j.criteria.len(), 1);
        assert!(j.warnings().is_empty(), "{:?}", j.warnings());
    }

    #[test]
    fn a_misspelled_key_is_caught_rather_than_ignored() {
        let d = Dir::new("typo");
        let e = err(&d, &TRIAGE.replace("repeats = 3", "repeat = 3"));
        assert!(e.contains("invalid TOML"), "{e}");
        assert!(e.contains("repeat"), "{e}");
    }

    #[test]
    fn a_pool_drawing_filter_needs_criteria() {
        let d = Dir::new("nopool");
        let e = err(&d, "id = \"j\"\nmodel = \"m\"\n");
        assert!(e.contains("no `[[criteria]]` are declared"), "{e}");
    }

    #[test]
    fn sample_filter_must_not_also_declare_a_pool() {
        let d = Dir::new("bothpool");
        let e = err(
            &d,
            &TRIAGE.replace("mode    = \"classify\"", "filter = \"sample\""),
        );
        assert!(e.contains("would never be used"), "{e}");
    }

    #[test]
    fn panels_fail_with_an_explanation_not_an_unknown_field() {
        let d = Dir::new("panel");
        let body = format!("{TRIAGE}\n[[member]]\nid = \"opus\"\nmodel = \"claude-opus-5\"\n");
        let e = err(&d, &body);
        assert!(e.contains("judge panel, which is v0.2"), "{e}");
    }

    #[test]
    fn repeats_must_be_at_least_one() {
        let d = Dir::new("zero");
        let e = err(&d, &TRIAGE.replace("repeats = 3", "repeats = 0"));
        assert!(e.contains("`repeats` must be at least 1"), "{e}");
    }

    /// The trap the contract calls out: two repeats cannot produce a majority.
    #[test]
    fn two_repeats_with_majority_vote_warns() {
        let d = Dir::new("two");
        let j = load(&d, &TRIAGE.replace("repeats = 3", "repeats = 2")).unwrap();
        let w = j.warnings();
        assert!(
            w.iter().any(|w| w.message.contains("no majority to take")),
            "{w:?}"
        );
    }

    #[test]
    fn one_repeat_warns_that_there_is_no_stability_ceiling() {
        let d = Dir::new("one");
        let j = load(&d, &TRIAGE.replace("repeats = 3", "repeats = 1")).unwrap();
        assert!(
            j.warnings()
                .iter()
                .any(|w| w.message.contains("stability ceiling"))
        );
    }

    #[test]
    fn declaring_an_ordinal_criterion_loads_but_warns() {
        let d = Dir::new("ordinal");
        let body = TRIAGE.replace(r#"type   = "enum""#, r#"type   = "ordinal""#);
        let j = load(&d, &body).unwrap();
        assert!(
            j.warnings()
                .iter()
                .any(|w| w.message.contains("distance-weighted"))
        );
    }

    #[test]
    fn a_missing_prompt_file_is_reported_by_name() {
        let d = Dir::new("prompt");
        let e = err(&d, &format!("prompt = \"nope.md\"\n{TRIAGE}"));
        assert!(e.contains("prompt `nope.md` could not be read"), "{e}");
    }

    /// Identity must move when `repeats` or `vote` does — otherwise the optimizer sees a
    /// better-scoring version of the same judge rather than a different one.
    #[test]
    fn identity_changes_with_repeats_and_vote() {
        let d = Dir::new("identity");
        let base = load(&d, TRIAGE).unwrap().identity;
        let more = load(&d, &TRIAGE.replace("repeats = 3", "repeats = 5"))
            .unwrap()
            .identity;
        let voted = load(&d, &format!("vote = \"unanimous\"\n{TRIAGE}"))
            .unwrap()
            .identity;

        assert_ne!(base, more);
        assert_ne!(base, voted);
        assert_eq!(base, load(&d, TRIAGE).unwrap().identity);
    }

    #[test]
    fn identity_covers_the_prompt_file() {
        let d = Dir::new("promptid");
        let body = format!("prompt = \"p.md\"\n{TRIAGE}");
        d.write("p.md", "Judge the ticket.");
        let before = load(&d, &body).unwrap().identity;
        d.write("p.md", "Judge the ticket carefully.");
        assert_ne!(before, load(&d, &body).unwrap().identity);
    }
}
