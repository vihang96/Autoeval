//! The migration ladder.
//!
//! `user_version` rather than a migrations table: it is a single integer SQLite already
//! maintains, it needs no bootstrapping, and there is exactly one writer.
//!
//! Timestamps are epoch milliseconds, not RFC-3339 text. Sortable without parsing, unambiguous
//! about zone, and no date dependency for a tool that never does calendar arithmetic. The one
//! exception is `annotations.labeled_at`, which is the annotator's own timestamp and is stored
//! verbatim because it is theirs, not ours.

use rusqlite::Connection;

/// Each entry is one step up the ladder. Append only — never edit a shipped step.
const STEPS: &[&str] = &[
    // v1 — runs, verdicts, usage, raters, annotations, cache.
    r#"
CREATE TABLE runs (
    id               TEXT PRIMARY KEY,
    judge_id         TEXT    NOT NULL,
    judge_identity   TEXT    NOT NULL,
    dataset_path     TEXT    NOT NULL,
    dataset_identity TEXT    NOT NULL,
    split            TEXT    NOT NULL,
    model            TEXT    NOT NULL,
    repeats          INTEGER NOT NULL,
    vote             TEXT    NOT NULL,
    started_at       INTEGER NOT NULL,
    finished_at      INTEGER,
    status           TEXT    NOT NULL
) STRICT;

-- One row per (criterion, target) per repeat. The repeat columns are in the key because a
-- variance run stores the *same* cell several times on purpose; without them the second
-- repeat would silently replace the first and self-agreement would read as perfect.
CREATE TABLE verdicts (
    run_id      TEXT    NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    sample_id   TEXT    NOT NULL,
    criterion   TEXT    NOT NULL,
    target      TEXT    NOT NULL,
    source      TEXT    NOT NULL,
    value_kind  TEXT    NOT NULL,
    value_text  TEXT,
    value_num   REAL,
    rationale   TEXT    NOT NULL DEFAULT '',
    repeat_kind TEXT    NOT NULL,
    repeat_idx  INTEGER NOT NULL,
    PRIMARY KEY (run_id, sample_id, criterion, target, repeat_kind, repeat_idx)
) STRICT;

CREATE INDEX verdicts_by_run ON verdicts(run_id);

-- Usage is rows, not log lines: the cost/stability frontier reads it back. Column names follow
-- the OpenTelemetry GenAI conventions so traces and columns share one vocabulary.
CREATE TABLE usage (
    run_id             TEXT    NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    sample_id          TEXT    NOT NULL,
    repeat_idx         INTEGER NOT NULL,
    model              TEXT    NOT NULL,
    input_tokens       INTEGER NOT NULL DEFAULT 0,
    output_tokens      INTEGER NOT NULL DEFAULT 0,
    cache_read_tokens  INTEGER NOT NULL DEFAULT 0,
    cache_write_tokens INTEGER NOT NULL DEFAULT 0,
    served_from_cache  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (run_id, sample_id, repeat_idx)
) STRICT;

CREATE TABLE raters (
    id         TEXT PRIMARY KEY,
    group_name TEXT NOT NULL DEFAULT '',
    languages  TEXT NOT NULL DEFAULT '[]',
    domains    TEXT NOT NULL DEFAULT '[]'
) STRICT;

CREATE TABLE annotations (
    sample_id  TEXT    NOT NULL,
    rater_id   TEXT    NOT NULL,
    criterion  TEXT    NOT NULL,
    target     TEXT    NOT NULL,
    value_kind TEXT    NOT NULL,
    value_text TEXT,
    value_num  REAL,
    rationale  TEXT    NOT NULL DEFAULT '',
    elapsed_ms INTEGER NOT NULL,
    labeled_at TEXT    NOT NULL DEFAULT '',
    round      TEXT,
    PRIMARY KEY (sample_id, rater_id, criterion, target)
) STRICT;

-- Provider responses, keyed by a hash that includes the repeat index. Re-running is then
-- free and offline, which is what makes replay a real provider rather than a test double.
CREATE TABLE cache (
    key        TEXT PRIMARY KEY,
    model      TEXT    NOT NULL,
    body       TEXT    NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;
"#,
];

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "journal_mode", "WAL")?;

    let at: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    for (i, step) in STEPS.iter().enumerate().skip(at as usize) {
        conn.execute_batch(step)?;
        conn.pragma_update(None, "user_version", (i + 1) as i64)?;
    }
    Ok(())
}
