//! SQLite persistence: runs, verdicts, usage, annotations, response cache.
//! Migrations are a `user_version` pragma ladder (`docs/STACK.md`).

mod schema;

use autoeval_core::annotation::{Annotation, Rater};
use autoeval_core::verdict::{Repeat, RepeatKind, Source, Value, Verdict};
use deadpool_sqlite::{Config, Pool, Runtime};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::path::Path;
use std::str::FromStr;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database pool: {0}")]
    Pool(String),
    #[error("stored row is not readable: {0}")]
    Corrupt(String),
}

pub type Result<T> = std::result::Result<T, Error>;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// -------------------------------------------------------------------------------------------
// rows
// -------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct NewRun {
    pub judge_id: String,
    pub judge_identity: String,
    pub dataset_path: String,
    pub dataset_identity: String,
    pub split: String,
    pub model: String,
    pub repeats: u32,
    pub vote: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    pub id: String,
    pub judge_id: String,
    pub judge_identity: String,
    pub dataset_path: String,
    pub dataset_identity: String,
    pub split: String,
    pub model: String,
    pub repeats: u32,
    pub vote: String,
    pub started_at: i64,
    pub status: String,
}

/// A verdict as stored: the verdict itself plus which sample it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredVerdict {
    pub sample_id: String,
    pub verdict: Verdict,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CallUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub served_from_cache: bool,
}

/// What a run cost, summed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageTotals {
    pub calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub served_from_cache: u64,
}

// -------------------------------------------------------------------------------------------
// value <-> columns
// -------------------------------------------------------------------------------------------

/// Values are split into `(kind, text, num)` rather than stored as a JSON blob, so agreement
/// queries can group by category in SQL instead of deserializing every row to find out what it
/// says.
fn to_cols(v: &Value) -> (&'static str, Option<String>, Option<f64>) {
    match v {
        Value::Bool(b) => ("bool", Some(b.to_string()), None),
        Value::Enum(s) => ("enum", Some(s.clone()), None),
        Value::Continuous(n) => ("continuous", None, Some(*n)),
    }
}

fn from_cols(kind: &str, text: Option<String>, num: Option<f64>) -> Result<Value> {
    let missing = || Error::Corrupt(format!("`{kind}` value with no payload"));
    match kind {
        "bool" => text
            .and_then(|t| t.parse().ok())
            .map(Value::Bool)
            .ok_or_else(missing),
        "enum" => text.map(Value::Enum).ok_or_else(missing),
        "continuous" => num.map(Value::Continuous).ok_or_else(missing),
        other => Err(Error::Corrupt(format!("unknown value kind `{other}`"))),
    }
}

// -------------------------------------------------------------------------------------------
// store
// -------------------------------------------------------------------------------------------

#[derive(Clone)]
pub struct Store {
    pool: Pool,
}

impl Store {
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::from_pool(
            Config::new(path.as_ref().to_path_buf())
                .create_pool(Runtime::Tokio1)
                .map_err(|e| Error::Pool(e.to_string()))?,
        )
        .await
    }

    /// In-memory, single connection. Used by tests and by `--cache bypass` dry runs.
    pub async fn open_in_memory() -> Result<Self> {
        let mut cfg = Config::new(":memory:");
        // A shared in-memory database is per-connection, so more than one would silently be
        // more than one database.
        cfg.pool = Some(deadpool_sqlite::PoolConfig::new(1));
        Self::from_pool(
            cfg.create_pool(Runtime::Tokio1)
                .map_err(|e| Error::Pool(e.to_string()))?,
        )
        .await
    }

    async fn from_pool(pool: Pool) -> Result<Self> {
        let store = Self { pool };
        store.with(|c| schema::migrate(c)).await?;
        Ok(store)
    }

    async fn with<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| Error::Pool(e.to_string()))?;
        conn.interact(move |c| f(c))
            .await
            .map_err(|e| Error::Pool(e.to_string()))?
            .map_err(Error::from)
    }

    // --- runs ---

    pub async fn start_run(&self, run: NewRun) -> Result<String> {
        let id = nanoid::nanoid!(12);
        let out = id.clone();
        self.with(move |c| {
            c.execute(
                "INSERT INTO runs (id, judge_id, judge_identity, dataset_path, dataset_identity,
                                   split, model, repeats, vote, started_at, status)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'running')",
                params![
                    id,
                    run.judge_id,
                    run.judge_identity,
                    run.dataset_path,
                    run.dataset_identity,
                    run.split,
                    run.model,
                    run.repeats,
                    run.vote,
                    now_ms()
                ],
            )
        })
        .await?;
        Ok(out)
    }

    pub async fn finish_run(&self, id: &str, status: &str) -> Result<()> {
        let (id, status) = (id.to_string(), status.to_string());
        self.with(move |c| {
            c.execute(
                "UPDATE runs SET finished_at = ?2, status = ?3 WHERE id = ?1",
                params![id, now_ms(), status],
            )
        })
        .await?;
        Ok(())
    }

    /// The most recent run for a judge. `align` reports on this unless told otherwise.
    pub async fn latest_run(&self, judge_id: &str) -> Result<Option<RunRow>> {
        let judge_id = judge_id.to_string();
        self.with(move |c| {
            c.query_row(
                "SELECT id, judge_id, judge_identity, dataset_path, dataset_identity, split,
                        model, repeats, vote, started_at, status
                   FROM runs WHERE judge_id = ?1 ORDER BY started_at DESC, rowid DESC LIMIT 1",
                params![judge_id],
                |r| {
                    Ok(RunRow {
                        id: r.get(0)?,
                        judge_id: r.get(1)?,
                        judge_identity: r.get(2)?,
                        dataset_path: r.get(3)?,
                        dataset_identity: r.get(4)?,
                        split: r.get(5)?,
                        model: r.get(6)?,
                        repeats: r.get(7)?,
                        vote: r.get(8)?,
                        started_at: r.get(9)?,
                        status: r.get(10)?,
                    })
                },
            )
            .optional()
        })
        .await
    }

    // --- verdicts ---

    /// One prepared statement in one transaction — a run inserts thousands of these.
    pub async fn insert_verdicts(&self, run_id: &str, rows: Vec<StoredVerdict>) -> Result<usize> {
        let run_id = run_id.to_string();
        self.with(move |c| {
            let tx = c.transaction()?;
            let n = write_verdicts(&tx, &run_id, &rows)?;
            tx.commit()?;
            Ok(n)
        })
        .await
    }

    pub async fn verdicts_for_run(&self, run_id: &str) -> Result<Vec<StoredVerdict>> {
        let run_id = run_id.to_string();
        let raw = self
            .with(move |c| {
                let mut st = c.prepare(
                    "SELECT sample_id, criterion, target, source, value_kind, value_text,
                            value_num, rationale, repeat_kind, repeat_idx
                       FROM verdicts WHERE run_id = ?1
                      ORDER BY sample_id, criterion, target, repeat_idx",
                )?;
                let rows = st
                    .query_map(params![run_id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, Option<f64>>(6)?,
                            r.get::<_, String>(7)?,
                            r.get::<_, String>(8)?,
                            r.get::<_, u32>(9)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .await?;

        raw.into_iter()
            .map(
                |(sample, criterion, target, source, kind, text, num, rationale, rk, idx)| {
                    Ok(StoredVerdict {
                        sample_id: sample,
                        verdict: Verdict {
                            criterion,
                            target,
                            value: from_cols(&kind, text, num)?,
                            source: Source::from_str(&source).map_err(|_| {
                                Error::Corrupt(format!("unknown source `{source}`"))
                            })?,
                            rationale,
                            repeat: Repeat {
                                kind: RepeatKind::from_str(&rk).map_err(|_| {
                                    Error::Corrupt(format!("unknown repeat `{rk}`"))
                                })?,
                                idx,
                            },
                        },
                    })
                },
            )
            .collect()
    }

    // --- usage ---

    pub async fn insert_usage(
        &self,
        run_id: &str,
        sample_id: &str,
        repeat_idx: u32,
        model: &str,
        u: CallUsage,
    ) -> Result<()> {
        let (run_id, sample_id, model) =
            (run_id.to_string(), sample_id.to_string(), model.to_string());
        self.with(move |c| {
            c.execute(
                "INSERT OR REPLACE INTO usage (run_id, sample_id, repeat_idx, model,
                     input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                     served_from_cache)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    run_id,
                    sample_id,
                    repeat_idx,
                    model,
                    u.input_tokens as i64,
                    u.output_tokens as i64,
                    u.cache_read_tokens as i64,
                    u.cache_write_tokens as i64,
                    u.served_from_cache as i64
                ],
            )
        })
        .await?;
        Ok(())
    }

    pub async fn usage_totals(&self, run_id: &str) -> Result<UsageTotals> {
        let run_id = run_id.to_string();
        self.with(move |c| {
            c.query_row(
                "SELECT COUNT(*), COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0),
                        COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(served_from_cache),0)
                   FROM usage WHERE run_id = ?1",
                params![run_id],
                |r| {
                    Ok(UsageTotals {
                        calls: r.get::<_, i64>(0)? as u64,
                        input_tokens: r.get::<_, i64>(1)? as u64,
                        output_tokens: r.get::<_, i64>(2)? as u64,
                        cache_read_tokens: r.get::<_, i64>(3)? as u64,
                        served_from_cache: r.get::<_, i64>(4)? as u64,
                    })
                },
            )
        })
        .await
    }

    // --- annotations ---

    pub async fn upsert_raters(&self, raters: Vec<Rater>) -> Result<usize> {
        self.with(move |c| {
            let tx = c.transaction()?;
            let mut n = 0;
            {
                let mut st = tx.prepare(
                    "INSERT OR REPLACE INTO raters (id, group_name, languages, domains)
                     VALUES (?1,?2,?3,?4)",
                )?;
                for r in &raters {
                    n += st.execute(params![
                        r.id,
                        r.group,
                        serde_json::to_string(&r.languages).unwrap_or_else(|_| "[]".into()),
                        serde_json::to_string(&r.domains).unwrap_or_else(|_| "[]".into()),
                    ])?;
                }
            }
            tx.commit()?;
            Ok(n)
        })
        .await
    }

    /// Annotations arrive pre-typed: the caller has already checked each value against its
    /// criterion's declared scale, because only it knows the judge.
    pub async fn insert_annotations(&self, rows: Vec<(Annotation, Value)>) -> Result<usize> {
        self.with(move |c| {
            let tx = c.transaction()?;
            let mut n = 0;
            {
                // Raters may be imported without a registry; a bare id is enough to group by.
                let mut ensure = tx.prepare("INSERT OR IGNORE INTO raters (id) VALUES (?1)")?;
                let mut st = tx.prepare(
                    "INSERT OR REPLACE INTO annotations (sample_id, rater_id, criterion, target,
                         value_kind, value_text, value_num, rationale, elapsed_ms, labeled_at,
                         round)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                )?;
                for (a, v) in &rows {
                    ensure.execute(params![a.rater_id])?;
                    let (kind, text, num) = to_cols(v);
                    n += st.execute(params![
                        a.sample_id,
                        a.rater_id,
                        a.criterion,
                        a.target,
                        kind,
                        text,
                        num,
                        a.rationale,
                        a.elapsed_ms as i64,
                        a.labeled_at,
                        a.round,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(n)
        })
        .await
    }

    /// Every annotation, with its rater's group. Ordered so a report is reproducible.
    pub async fn annotations(&self) -> Result<Vec<StoredAnnotation>> {
        let raw = self
            .with(|c| {
                let mut st = c.prepare(
                    "SELECT a.sample_id, a.rater_id, COALESCE(r.group_name,''), a.criterion,
                            a.target, a.value_kind, a.value_text, a.value_num, a.elapsed_ms
                       FROM annotations a LEFT JOIN raters r ON r.id = a.rater_id
                      ORDER BY a.sample_id, a.criterion, a.target, a.rater_id",
                )?;
                st.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<f64>>(7)?,
                        r.get::<_, i64>(8)? as u64,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await?;

        raw.into_iter()
            .map(
                |(sample_id, rater_id, group, criterion, target, kind, text, num, elapsed_ms)| {
                    Ok(StoredAnnotation {
                        sample_id,
                        rater_id,
                        group,
                        criterion,
                        target,
                        value: from_cols(&kind, text, num)?,
                        elapsed_ms,
                    })
                },
            )
            .collect()
    }

    // --- cache ---

    pub async fn cache_get(&self, key: &str) -> Result<Option<String>> {
        let key = key.to_string();
        self.with(move |c| {
            c.query_row("SELECT body FROM cache WHERE key = ?1", params![key], |r| {
                r.get(0)
            })
            .optional()
        })
        .await
    }

    pub async fn cache_put(&self, key: &str, model: &str, body: &str) -> Result<()> {
        let (key, model, body) = (key.to_string(), model.to_string(), body.to_string());
        self.with(move |c| {
            c.execute(
                "INSERT OR REPLACE INTO cache (key, model, body, created_at) VALUES (?1,?2,?3,?4)",
                params![key, model, body, now_ms()],
            )
        })
        .await?;
        Ok(())
    }

    pub async fn cache_len(&self) -> Result<usize> {
        self.with(|c| c.query_row("SELECT COUNT(*) FROM cache", [], |r| r.get::<_, i64>(0)))
            .await
            .map(|n| n as usize)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredAnnotation {
    pub sample_id: String,
    pub rater_id: String,
    pub group: String,
    pub criterion: String,
    pub target: String,
    pub value: Value,
    pub elapsed_ms: u64,
}

fn write_verdicts(
    tx: &Transaction,
    run_id: &str,
    rows: &[StoredVerdict],
) -> rusqlite::Result<usize> {
    let mut st = tx.prepare(
        "INSERT OR REPLACE INTO verdicts (run_id, sample_id, criterion, target, source,
             value_kind, value_text, value_num, rationale, repeat_kind, repeat_idx)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    )?;
    let mut n = 0;
    for row in rows {
        let v = &row.verdict;
        let (kind, text, num) = to_cols(&v.value);
        n += st.execute(params![
            run_id,
            row.sample_id,
            v.criterion,
            v.target,
            v.source.to_string(),
            kind,
            text,
            num,
            v.rationale,
            v.repeat.kind.to_string(),
            v.repeat.idx,
        ])?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(criterion: &str, value: &str, repeat: u32) -> Verdict {
        Verdict {
            criterion: criterion.into(),
            target: "output.label".into(),
            value: Value::Enum(value.into()),
            source: Source::Judge,
            rationale: "because".into(),
            repeat: Repeat::judge(repeat),
        }
    }

    fn stored(sample: &str, criterion: &str, value: &str, repeat: u32) -> StoredVerdict {
        StoredVerdict {
            sample_id: sample.into(),
            verdict: verdict(criterion, value, repeat),
        }
    }

    async fn store() -> Store {
        Store::open_in_memory().await.unwrap()
    }

    async fn a_run(s: &Store) -> String {
        s.start_run(NewRun {
            judge_id: "triage".into(),
            judge_identity: "abc".into(),
            dataset_path: "d.jsonl".into(),
            dataset_identity: "def".into(),
            split: "test".into(),
            model: "claude-opus-5".into(),
            repeats: 3,
            vote: "majority".into(),
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn migrations_are_idempotent_across_opens() {
        let s = store().await;
        // Running the ladder again must be a no-op rather than a duplicate-table error.
        s.with(|c| schema::migrate(c)).await.unwrap();
        assert_eq!(s.cache_len().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_run_round_trips_and_is_findable_by_judge() {
        let s = store().await;
        let id = a_run(&s).await;
        let found = s.latest_run("triage").await.unwrap().unwrap();
        assert_eq!(found.id, id);
        assert_eq!(found.repeats, 3);
        assert_eq!(found.status, "running");

        s.finish_run(&id, "complete").await.unwrap();
        assert_eq!(
            s.latest_run("triage").await.unwrap().unwrap().status,
            "complete"
        );
        assert!(s.latest_run("nobody").await.unwrap().is_none());
    }

    /// Invariant 1 (`DESIGN.md` §8). Repeats of the same cell are distinct rows; if the repeat
    /// index were not in the key, a variance run would overwrite itself and every judge would
    /// look perfectly stable.
    #[tokio::test]
    async fn repeats_of_one_cell_are_separate_rows() {
        let s = store().await;
        let id = a_run(&s).await;
        s.insert_verdicts(
            &id,
            vec![
                stored("t-1", "queue", "billing", 0),
                stored("t-1", "queue", "technical", 1),
                stored("t-1", "queue", "billing", 2),
            ],
        )
        .await
        .unwrap();

        let back = s.verdicts_for_run(&id).await.unwrap();
        assert_eq!(back.len(), 3, "each repeat must survive");
        let values: Vec<_> = back
            .iter()
            .filter_map(|v| v.verdict.value.category())
            .collect();
        assert_eq!(values, ["billing", "technical", "billing"]);
    }

    #[tokio::test]
    async fn re_inserting_the_same_repeat_replaces_rather_than_duplicates() {
        let s = store().await;
        let id = a_run(&s).await;
        s.insert_verdicts(&id, vec![stored("t-1", "queue", "billing", 0)])
            .await
            .unwrap();
        s.insert_verdicts(&id, vec![stored("t-1", "queue", "other", 0)])
            .await
            .unwrap();

        let back = s.verdicts_for_run(&id).await.unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].verdict.value, Value::Enum("other".into()));
    }

    #[tokio::test]
    async fn all_three_value_kinds_survive_a_round_trip() {
        let s = store().await;
        let id = a_run(&s).await;
        let mut rows = Vec::new();
        for (i, v) in [
            Value::Bool(true),
            Value::Enum("x".into()),
            Value::Continuous(1.5),
        ]
        .into_iter()
        .enumerate()
        {
            let mut sv = stored("t-1", &format!("c{i}"), "unused", 0);
            sv.verdict.value = v;
            rows.push(sv);
        }
        s.insert_verdicts(&id, rows).await.unwrap();

        let back = s.verdicts_for_run(&id).await.unwrap();
        let values: Vec<_> = back.iter().map(|v| v.verdict.value.clone()).collect();
        assert_eq!(
            values,
            [
                Value::Bool(true),
                Value::Enum("x".into()),
                Value::Continuous(1.5)
            ]
        );
    }

    #[tokio::test]
    async fn usage_sums_over_a_run() {
        let s = store().await;
        let id = a_run(&s).await;
        for (i, cached) in [(0u32, false), (1, true)] {
            s.insert_usage(
                &id,
                "t-1",
                i,
                "claude-opus-5",
                CallUsage {
                    input_tokens: 100,
                    output_tokens: 20,
                    served_from_cache: cached,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        }
        let t = s.usage_totals(&id).await.unwrap();
        assert_eq!(t.calls, 2);
        assert_eq!(t.input_tokens, 200);
        assert_eq!(t.served_from_cache, 1);
    }

    #[tokio::test]
    async fn annotations_carry_their_rater_group_through() {
        let s = store().await;
        s.upsert_raters(vec![Rater {
            id: "u_a".into(),
            group: "expert".into(),
            languages: vec!["en".into()],
            domains: vec![],
        }])
        .await
        .unwrap();

        let a = Annotation {
            sample_id: "t-1".into(),
            rater_id: "u_a".into(),
            criterion: "queue".into(),
            target: "output.label".into(),
            value: serde_json::json!("billing"),
            rationale: String::new(),
            elapsed_ms: 4200,
            labeled_at: "2026-08-07T10:12:03Z".into(),
            round: None,
        };
        s.insert_annotations(vec![(a, Value::Enum("billing".into()))])
            .await
            .unwrap();

        let back = s.annotations().await.unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].group, "expert");
        assert_eq!(back[0].elapsed_ms, 4200);
    }

    /// Importing annotations must not require a registry first — a bare rater id is enough to
    /// group by, and demanding one would block the common case for no gain.
    #[tokio::test]
    async fn an_unregistered_rater_is_created_on_import() {
        let s = store().await;
        let a = Annotation {
            sample_id: "t-1".into(),
            rater_id: "stranger".into(),
            criterion: "queue".into(),
            target: "output.label".into(),
            value: serde_json::json!(true),
            rationale: String::new(),
            elapsed_ms: 1,
            labeled_at: String::new(),
            round: None,
        };
        s.insert_annotations(vec![(a, Value::Bool(true))])
            .await
            .unwrap();
        let back = s.annotations().await.unwrap();
        assert_eq!(back[0].rater_id, "stranger");
        assert_eq!(back[0].group, "", "ungrouped, but present");
    }

    #[tokio::test]
    async fn cache_round_trips_and_misses_are_none() {
        let s = store().await;
        assert!(s.cache_get("nope").await.unwrap().is_none());
        s.cache_put("k1", "claude-opus-5", "{\"ok\":true}")
            .await
            .unwrap();
        assert_eq!(s.cache_get("k1").await.unwrap().unwrap(), "{\"ok\":true}");
        assert_eq!(s.cache_len().await.unwrap(), 1);
    }

    #[tokio::test]
    async fn a_corrupt_value_kind_is_reported_rather_than_guessed() {
        assert!(matches!(
            from_cols("bool", None, None),
            Err(Error::Corrupt(_))
        ));
        assert!(matches!(
            from_cols("wat", Some("x".into()), None),
            Err(Error::Corrupt(_))
        ));
    }
}
