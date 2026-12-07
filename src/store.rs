//! SQLite persistence: keys, conversation transcripts, request log, calibration.
//!
//! The old proxy kept transcripts in a process-local `OrderedDict`, so a
//! restart forgot every conversation and a client that sent only a tail lost
//! its head permanently. Here the transcript is on disk, which also gives the
//! control room something true to show.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::config::redact;
use crate::error::{join_err, Result};
use crate::message::Message;

const SCHEMA: &str = r#"
create table if not exists meta (
    key   text primary key,
    value text not null
);
create table if not exists keys (
    label          text primary key,
    api_key        text not null,
    username       text,
    is_pro         integer not null default 0,
    added          integer not null,
    state          text not null default 'unknown',
    last_status    integer,
    last_error     text,
    checked_at     integer,
    cooldown_until integer,
    balance        text,
    ok_count       integer not null default 0,
    fail_count     integer not null default 0,
    priority       integer not null default 0
);
create table if not exists conversations (
    id         text primary key,
    model      text,
    turns      integer not null default 0,
    est_tokens integer not null default 0,
    ratio      real,
    created_at integer not null,
    updated_at integer not null
);
create table if not exists messages (
    id          integer primary key autoincrement,
    conv_id     text not null,
    seq         integer not null,
    role        text not null,
    fingerprint text not null,
    tokens      integer not null,
    payload     text not null
);
create index if not exists messages_conv on messages(conv_id, seq);
create table if not exists requests (
    id                text primary key,
    at                integer not null,
    route             text not null,
    model             text,
    conv_id           text,
    key_label         text,
    status            integer not null,
    upstream_ms       integer not null default 0,
    total_ms          integer not null default 0,
    est_tokens        integer not null default 0,
    prompt_tokens     integer,
    completion_tokens integer,
    restored          integer not null default 0,
    trimmed           integer not null default 0,
    truncated         integer not null default 0,
    ratio             real not null default 1.0,
    cap               integer not null default 0,
    stream            integer not null default 0,
    finish_reason     text,
    error             text,
    client            text
);
create index if not exists requests_at on requests(at desc);
create table if not exists model_stats (
    model      text primary key,
    samples    integer not null default 0,
    ratio      real not null default 1.0,
    updated_at integer not null
);
"#;

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyRecord {
    pub label: String,
    #[serde(skip)]
    pub api_key: String,
    pub username: Option<String>,
    pub is_pro: bool,
    pub added: i64,
    pub state: String,
    pub last_status: Option<i64>,
    pub last_error: Option<String>,
    pub checked_at: Option<i64>,
    pub cooldown_until: Option<i64>,
    pub balance: Option<String>,
    pub ok_count: i64,
    pub fail_count: i64,
    pub priority: i64,
    /// Derived, safe to show: never the credential itself.
    pub mask: String,
}

impl KeyRecord {
    pub fn new(label: impl Into<String>, api_key: impl Into<String>) -> Self {
        let api_key = api_key.into();
        Self {
            label: label.into(),
            mask: redact(&api_key),
            api_key,
            username: None,
            is_pro: false,
            added: now_secs(),
            state: "unknown".into(),
            last_status: None,
            last_error: None,
            checked_at: None,
            cooldown_until: None,
            balance: None,
            ok_count: 0,
            fail_count: 0,
            priority: 0,
        }
    }

    pub fn cooling_down(&self) -> bool {
        self.cooldown_until
            .map(|until| until > now_secs())
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ConversationSummary {
    pub id: String,
    pub model: Option<String>,
    pub turns: i64,
    pub est_tokens: i64,
    pub ratio: Option<f64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RequestRecord {
    pub id: String,
    pub at: i64,
    pub route: String,
    pub model: Option<String>,
    pub conv_id: Option<String>,
    pub key_label: Option<String>,
    pub status: u16,
    pub upstream_ms: i64,
    pub total_ms: i64,
    pub est_tokens: i64,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub restored: i64,
    pub trimmed: i64,
    pub truncated: i64,
    pub ratio: f64,
    pub cap: i64,
    pub stream: bool,
    pub finish_reason: Option<String>,
    pub error: Option<String>,
    pub client: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Stats {
    pub requests: i64,
    pub requests_24h: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub restored: i64,
    pub trimmed: i64,
    pub truncated: i64,
    pub avg_upstream_ms: i64,
    pub errors: i64,
    pub conversations: i64,
    pub stored_messages: i64,
}

impl Store {
    pub async fn open(path: PathBuf) -> Result<Self> {
        tokio::task::spawn_blocking(move || Store::open_blocking(&path))
            .await
            .map_err(join_err)?
    }

    fn open_blocking(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        let conn = Connection::open(path)?;
        // PRAGMA journal_mode returns the resulting mode as a row.
        let _mode: String = conn.query_row("pragma journal_mode=wal", [], |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "normal")?;
        conn.pragma_update(None, "foreign_keys", "on")?;
        conn.pragma_update(None, "busy_timeout", 5_000)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Store {
            conn: Arc::new(Mutex::new(conn)),
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Run a blocking closure on the pool thread.
    async fn call<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn.lock().unwrap_or_else(|e| e.into_inner());
            f(&guard)
        })
        .await
        .map_err(join_err)?
    }

    // -- meta ------------------------------------------------------------- #

    pub async fn meta_get(&self, key: &str) -> Result<Option<String>> {
        let key = key.to_string();
        self.call(move |conn| {
            Ok(conn
                .query_row("select value from meta where key = ?1", params![key], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?)
        })
        .await
    }

    pub async fn meta_set(&self, key: &str, value: &str) -> Result<()> {
        let (key, value) = (key.to_string(), value.to_string());
        self.call(move |conn| {
            conn.execute(
                "insert into meta(key, value) values (?1, ?2)
                 on conflict(key) do update set value = excluded.value",
                params![key, value],
            )?;
            Ok(())
        })
        .await
    }

    // -- keys ------------------------------------------------------------- #

    pub async fn list_keys(&self) -> Result<Vec<KeyRecord>> {
        self.call(|conn| {
            let mut stmt = conn.prepare(
                "select label, api_key, username, is_pro, added, state, last_status, last_error,
                        checked_at, cooldown_until, balance, ok_count, fail_count, priority
                 from keys order by priority desc, label asc",
            )?;
            let rows = stmt.query_map([], |r| {
                let api_key: String = r.get(1)?;
                Ok(KeyRecord {
                    label: r.get(0)?,
                    mask: redact(&api_key),
                    api_key,
                    username: r.get(2)?,
                    is_pro: r.get::<_, i64>(3)? != 0,
                    added: r.get(4)?,
                    state: r.get(5)?,
                    last_status: r.get(6)?,
                    last_error: r.get(7)?,
                    checked_at: r.get(8)?,
                    cooldown_until: r.get(9)?,
                    balance: r.get(10)?,
                    ok_count: r.get(11)?,
                    fail_count: r.get(12)?,
                    priority: r.get(13)?,
                })
            })?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await
    }

    pub async fn upsert_key(&self, key: KeyRecord) -> Result<()> {
        self.call(move |conn| {
            conn.execute(
                "insert into keys(label, api_key, username, is_pro, added, state, last_status,
                                  last_error, checked_at, cooldown_until, balance, ok_count,
                                  fail_count, priority)
                 values (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
                 on conflict(label) do update set
                    api_key = excluded.api_key,
                    username = coalesce(excluded.username, keys.username),
                    is_pro = excluded.is_pro,
                    state = excluded.state,
                    last_status = excluded.last_status,
                    last_error = excluded.last_error,
                    checked_at = excluded.checked_at,
                    cooldown_until = excluded.cooldown_until,
                    balance = coalesce(excluded.balance, keys.balance),
                    priority = excluded.priority",
                params![
                    key.label,
                    key.api_key,
                    key.username,
                    key.is_pro as i64,
                    key.added,
                    key.state,
                    key.last_status,
                    key.last_error,
                    key.checked_at,
                    key.cooldown_until,
                    key.balance,
                    key.ok_count,
                    key.fail_count,
                    key.priority
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn delete_key(&self, label: &str) -> Result<bool> {
        let label = label.to_string();
        self.call(move |conn| {
            let n = conn.execute("delete from keys where label = ?1", params![label])?;
            Ok(n > 0)
        })
        .await
    }

    /// Healthy keys first, cooling ones last but still present.
    pub async fn ordered_keys(&self) -> Result<Vec<KeyRecord>> {
        let mut keys = self.list_keys().await?;
        let now = now_secs();
        keys.sort_by_key(|k| {
            let cooling = k.cooldown_until.map(|u| u > now).unwrap_or(false);
            let penalised = k.state == "auth_failed";
            (cooling, penalised, -k.priority, -(k.ok_count - k.fail_count))
        });
        Ok(keys)
    }

    pub async fn note_key_result(
        &self,
        label: &str,
        state: &str,
        status: Option<u16>,
        error: Option<&str>,
        cooldown_secs: i64,
    ) -> Result<()> {
        let (label, state, error) = (
            label.to_string(),
            state.to_string(),
            error.map(|e| e.to_string()),
        );
        let now = now_secs();
        let cooldown = if cooldown_secs > 0 {
            Some(now + cooldown_secs)
        } else {
            None
        };
        self.call(move |conn| {
            let ok = state == "ok";
            conn.execute(
                "update keys set state = ?2, last_status = ?3, last_error = ?4,
                        checked_at = ?5, cooldown_until = ?6,
                        ok_count = ok_count + ?7, fail_count = fail_count + ?8
                 where label = ?1",
                params![
                    label,
                    state,
                    status.map(|s| s as i64),
                    error,
                    now,
                    cooldown,
                    ok as i64,
                    (!ok) as i64
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn set_key_balance(&self, label: &str, balance: &str) -> Result<()> {
        let (label, balance) = (label.to_string(), balance.to_string());
        self.call(move |conn| {
            conn.execute(
                "update keys set balance = ?2 where label = ?1",
                params![label, balance],
            )?;
            Ok(())
        })
        .await
    }

    // -- conversations ---------------------------------------------------- #

    /// Replace the stored transcript for a conversation.
    ///
    /// Replace, not append: the guard already produced the authoritative list
    /// for this turn, and appending would duplicate every turn the client
    /// re-sends in full.
    pub async fn save_conversation(
        &self,
        conv_id: &str,
        model: Option<&str>,
        messages: &[Message],
        tokens: &[u32],
        max_turns: u32,
        ratio: f64,
    ) -> Result<()> {
        let conv_id = conv_id.to_string();
        let model = model.map(|m| m.to_string());
        let now = now_secs();

        let start = messages.len().saturating_sub(max_turns as usize);
        let mut payloads = Vec::with_capacity(messages.len() - start);
        let mut est_total: i64 = 0;
        for (seq, msg) in messages.iter().enumerate().skip(start) {
            let payload = serde_json::to_string(msg)?;
            let tokens = tokens.get(seq).copied().unwrap_or(1) as i64;
            est_total += tokens;
            payloads.push((seq as i64, msg.role.clone(), msg.fingerprint(), tokens, payload));
        }

        self.call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            tx.execute("delete from messages where conv_id = ?1", params![conv_id])?;
            {
                let mut stmt = tx.prepare(
                    "insert into messages(conv_id, seq, role, fingerprint, tokens, payload)
                     values (?1,?2,?3,?4,?5,?6)",
                )?;
                for (seq, role, fingerprint, tokens, payload) in &payloads {
                    stmt.execute(params![conv_id, seq, role, fingerprint, tokens, payload])?;
                }
            }
            tx.execute(
                "insert into conversations(id, model, turns, est_tokens, ratio, created_at, updated_at)
                 values (?1,?2,?3,?4,?5,?6,?6)
                 on conflict(id) do update set
                    model = coalesce(excluded.model, conversations.model),
                    turns = excluded.turns,
                    est_tokens = excluded.est_tokens,
                    ratio = excluded.ratio,
                    updated_at = excluded.updated_at",
                params![
                    conv_id,
                    model,
                    payloads.len() as i64,
                    est_total,
                    ratio,
                    now
                ],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn load_conversation(
        &self,
        conv_id: &str,
    ) -> Result<Option<(Vec<Message>, ConversationSummary)>> {
        let conv_id = conv_id.to_string();
        self.call(move |conn| {
            let summary = conn
                .query_row(
                    "select id, model, turns, est_tokens, ratio, created_at, updated_at
                     from conversations where id = ?1",
                    params![conv_id],
                    |r| {
                        Ok(ConversationSummary {
                            id: r.get(0)?,
                            model: r.get(1)?,
                            turns: r.get(2)?,
                            est_tokens: r.get(3)?,
                            ratio: r.get(4)?,
                            created_at: r.get(5)?,
                            updated_at: r.get(6)?,
                        })
                    },
                )
                .optional()?;
            let Some(summary) = summary else {
                return Ok(None);
            };
            let mut stmt = conn.prepare(
                "select payload from messages where conv_id = ?1 order by seq asc",
            )?;
            let rows = stmt.query_map(params![conv_id], |r| r.get::<_, String>(0))?;
            let mut messages = Vec::new();
            let mut unparsed = 0usize;
            for row in rows {
                let raw = row?;
                match serde_json::from_str::<Message>(&raw) {
                    Ok(msg) => messages.push(msg),
                    Err(_) => unparsed += 1,
                }
            }
            if unparsed > 0 && messages.is_empty() {
                return Ok(None);
            }
            Ok(Some((messages, summary)))
        })
        .await
    }

    pub async fn list_conversations(&self, limit: i64) -> Result<Vec<ConversationSummary>> {
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "select id, model, turns, est_tokens, ratio, created_at, updated_at
                 from conversations order by updated_at desc limit ?1",
            )?;
            let rows = stmt.query_map(params![limit], |r| {
                Ok(ConversationSummary {
                    id: r.get(0)?,
                    model: r.get(1)?,
                    turns: r.get(2)?,
                    est_tokens: r.get(3)?,
                    ratio: r.get(4)?,
                    created_at: r.get(5)?,
                    updated_at: r.get(6)?,
                })
            })?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await
    }

    pub async fn delete_conversation(&self, conv_id: &str) -> Result<bool> {
        let conv_id = conv_id.to_string();
        self.call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            tx.execute("delete from messages where conv_id = ?1", params![conv_id])?;
            let n = tx.execute("delete from conversations where id = ?1", params![conv_id])?;
            tx.commit()?;
            Ok(n > 0)
        })
        .await
    }

    pub async fn prune_conversations(&self, keep: u32) -> Result<usize> {
        let keep = keep as i64;
        self.call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            let stale: Vec<String> = {
                let mut stmt = tx.prepare(
                    "select id from conversations order by updated_at desc limit -1 offset ?1",
                )?;
                let rows = stmt.query_map(params![keep], |r| r.get::<_, String>(0))?;
                rows.collect::<std::result::Result<Vec<_>, _>>()?
            };
            for id in &stale {
                tx.execute("delete from messages where conv_id = ?1", params![id])?;
                tx.execute("delete from conversations where id = ?1", params![id])?;
            }
            tx.commit()?;
            Ok(stale.len())
        })
        .await
    }

    pub async fn clear_conversations(&self) -> Result<()> {
        self.call(|conn| {
            conn.execute_batch("delete from messages; delete from conversations;")?;
            Ok(())
        })
        .await
    }

    /// Every stored turn of one conversation, for the inspector.
    pub async fn conversation_messages(&self, conv_id: &str, limit: i64) -> Result<Vec<Message>> {
        let conv_id = conv_id.to_string();
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "select payload from messages where conv_id = ?1 order by seq desc limit ?2",
            )?;
            let rows = stmt.query_map(params![conv_id, limit], |r| r.get::<_, String>(0))?;
            let mut out = Vec::new();
            for row in rows {
                let raw = row?;
                if let Ok(msg) = serde_json::from_str::<Message>(&raw) {
                    out.push(msg);
                }
            }
            out.reverse();
            Ok(out)
        })
        .await
    }

    // -- request log ------------------------------------------------------ #

    pub async fn insert_request(&self, record: RequestRecord) -> Result<()> {
        self.call(move |conn| {
            conn.execute(
                "insert or replace into requests(id, at, route, model, conv_id, key_label, status,
                    upstream_ms, total_ms, est_tokens, prompt_tokens, completion_tokens,
                    restored, trimmed, truncated, ratio, cap, stream, finish_reason, error, client)
                 values (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
                params![
                    record.id,
                    record.at,
                    record.route,
                    record.model,
                    record.conv_id,
                    record.key_label,
                    record.status as i64,
                    record.upstream_ms,
                    record.total_ms,
                    record.est_tokens,
                    record.prompt_tokens,
                    record.completion_tokens,
                    record.restored,
                    record.trimmed,
                    record.truncated,
                    record.ratio,
                    record.cap,
                    record.stream as i64,
                    record.finish_reason,
                    record.error,
                    record.client
                ],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn list_requests(&self, limit: i64, offset: i64) -> Result<Vec<RequestRecord>> {
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "select id, at, route, model, conv_id, key_label, status, upstream_ms, total_ms,
                        est_tokens, prompt_tokens, completion_tokens, restored, trimmed, truncated,
                        ratio, cap, stream, finish_reason, error, client
                 from requests order by at desc limit ?1 offset ?2",
            )?;
            let rows = stmt.query_map(params![limit, offset], |r| {
                Ok(RequestRecord {
                    id: r.get(0)?,
                    at: r.get(1)?,
                    route: r.get(2)?,
                    model: r.get(3)?,
                    conv_id: r.get(4)?,
                    key_label: r.get(5)?,
                    status: r.get::<_, i64>(6)? as u16,
                    upstream_ms: r.get(7)?,
                    total_ms: r.get(8)?,
                    est_tokens: r.get(9)?,
                    prompt_tokens: r.get(10)?,
                    completion_tokens: r.get(11)?,
                    restored: r.get(12)?,
                    trimmed: r.get(13)?,
                    truncated: r.get(14)?,
                    ratio: r.get(15)?,
                    cap: r.get(16)?,
                    stream: r.get::<_, i64>(17)? != 0,
                    finish_reason: r.get(18)?,
                    error: r.get(19)?,
                    client: r.get(20)?,
                })
            })?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await
    }

    pub async fn prune_requests(&self, keep: u32) -> Result<usize> {
        let keep = keep as i64;
        self.call(move |conn| {
            let n = conn.execute(
                "delete from requests where id in (
                    select id from requests order by at desc limit -1 offset ?1)",
                params![keep],
            )?;
            Ok(n)
        })
        .await
    }

    pub async fn stats(&self) -> Result<Stats> {
        let since = now_secs() - 86_400;
        self.call(move |conn| {
            let mut stats = Stats::default();
            stats.requests =
                conn.query_row("select count(*) from requests", [], |r| r.get(0))?;
            stats.requests_24h = conn.query_row(
                "select count(*) from requests where at >= ?1",
                params![since],
                |r| r.get(0),
            )?;
            stats.prompt_tokens = conn
                .query_row(
                    "select coalesce(sum(prompt_tokens),0) from requests",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            stats.completion_tokens = conn
                .query_row(
                    "select coalesce(sum(completion_tokens),0) from requests",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            stats.restored = conn
                .query_row("select coalesce(sum(restored),0) from requests", [], |r| r.get(0))
                .unwrap_or(0);
            stats.trimmed = conn
                .query_row("select coalesce(sum(trimmed),0) from requests", [], |r| r.get(0))
                .unwrap_or(0);
            stats.truncated = conn
                .query_row("select coalesce(sum(truncated),0) from requests", [], |r| r.get(0))
                .unwrap_or(0);
            stats.avg_upstream_ms = conn
                .query_row(
                    "select coalesce(avg(upstream_ms),0) from requests where status = 200",
                    [],
                    |r| r.get::<_, f64>(0),
                )
                .unwrap_or(0.0) as i64;
            stats.errors = conn
                .query_row(
                    "select count(*) from requests where status >= 400 or error is not null",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            stats.conversations =
                conn.query_row("select count(*) from conversations", [], |r| r.get(0))?;
            stats.stored_messages = conn.query_row("select count(*) from messages", [], |r| r.get(0))?;
            Ok(stats)
        })
        .await
    }

    // -- calibration ------------------------------------------------------ #

    pub async fn model_ratio(&self, model: &str) -> Result<Option<f64>> {
        let model = model.to_string();
        self.call(move |conn| {
            Ok(conn
                .query_row(
                    "select ratio from model_stats where model = ?1",
                    params![model],
                    |r| r.get::<_, f64>(0),
                )
                .optional()?)
        })
        .await
    }

    /// Exponential moving average of measured/estimated, so one odd turn does
    /// not redefine the tokenizer.
    pub async fn note_model_ratio(&self, model: &str, actual: i64, estimated: i64) -> Result<()> {
        if actual <= 0 || estimated <= 0 {
            return Ok(());
        }
        let observed = actual as f64 / estimated as f64;
        if !(0.2..=3.0).contains(&observed) {
            return Ok(());
        }
        let (model, now) = (model.to_string(), now_secs());
        self.call(move |conn| {
            let previous: Option<f64> = conn
                .query_row(
                    "select ratio from model_stats where model = ?1",
                    params![model],
                    |r| r.get(0),
                )
                .optional()?;
            let next = match previous {
                Some(p) => 0.6 * p + 0.4 * observed,
                None => observed,
            };
            conn.execute(
                "insert into model_stats(model, samples, ratio, updated_at) values (?1, 1, ?2, ?3)
                 on conflict(model) do update set
                    samples = samples + 1,
                    ratio = ?2,
                    updated_at = ?3",
                params![model, next, now],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn model_ratios(&self) -> Result<Vec<(String, i64, f64)>> {
        self.call(|conn| {
            let mut stmt =
                conn.prepare("select model, samples, ratio from model_stats order by model")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn temp_store() -> (Store, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("t.sqlite3")).await.unwrap();
        (store, dir)
    }

    #[tokio::test]
    async fn keys_round_trip_without_serialising_the_secret() {
        let (store, _dir) = temp_store().await;
        let mut key = KeyRecord::new("default", "sk-test-1234567890abcdef");
        key.username = Some("someone".into());
        store.upsert_key(key).await.unwrap();

        let keys = store.list_keys().await.unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].label, "default");
        assert_eq!(keys[0].api_key, "sk-test-1234567890abcdef");

        let json = serde_json::to_string(&keys[0]).unwrap();
        assert!(!json.contains("1234567890"), "key leaked into json: {json}");
        assert!(json.contains("mask"));
    }

    #[tokio::test]
    async fn a_cooling_key_sorts_last_but_survives() {
        let (store, _dir) = temp_store().await;
        store
            .upsert_key(KeyRecord::new("a", "sk-aaaaaaaaaaaaaaaa"))
            .await
            .unwrap();
        store
            .upsert_key(KeyRecord::new("b", "sk-bbbbbbbbbbbbbbbb"))
            .await
            .unwrap();
        store
            .note_key_result("a", "rate_limited", Some(429), Some("daily cap"), 3_600)
            .await
            .unwrap();
        let keys = store.ordered_keys().await.unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].label, "b");
        assert!(keys[1].cooling_down());
    }

    #[tokio::test]
    async fn a_transcript_survives_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sqlite3");
        let messages = vec![
            Message::new("system", "sys"),
            Message::new("user", "hello"),
            Message::new("assistant", "hi"),
        ];
        {
            let store = Store::open(path.clone()).await.unwrap();
            store
                .save_conversation("c1", Some("glm-5.3-flash"), &messages, &[1, 2, 3], 600, 1.1)
                .await
                .unwrap();
        }
        let store = Store::open(path).await.unwrap();
        let (loaded, summary) = store.load_conversation("c1").await.unwrap().unwrap();
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[1].text(), "hello");
        assert_eq!(summary.turns, 3);
        assert_eq!(summary.est_tokens, 6);
    }

    #[tokio::test]
    async fn saving_again_replaces_instead_of_duplicating() {
        let (store, _dir) = temp_store().await;
        let first = vec![Message::new("user", "a")];
        let second = vec![Message::new("user", "a"), Message::new("assistant", "b")];
        store
            .save_conversation("c", None, &first, &[1], 600, 1.0)
            .await
            .unwrap();
        store
            .save_conversation("c", None, &second, &[1, 1], 600, 1.0)
            .await
            .unwrap();
        let (loaded, _) = store.load_conversation("c").await.unwrap().unwrap();
        assert_eq!(loaded.len(), 2);
    }

    #[tokio::test]
    async fn memory_turns_bounds_each_conversation() {
        let (store, _dir) = temp_store().await;
        let messages: Vec<Message> = (0..50)
            .map(|i| Message::new("user", format!("m{i}")))
            .collect();
        let tokens = vec![1u32; messages.len()];
        store
            .save_conversation("c", None, &messages, &tokens, 10, 1.0)
            .await
            .unwrap();
        let (loaded, _) = store.load_conversation("c").await.unwrap().unwrap();
        assert_eq!(loaded.len(), 10);
        assert_eq!(loaded.last().unwrap().text(), "m49");
    }

    #[tokio::test]
    async fn pruning_keeps_the_most_recent_conversations() {
        let (store, _dir) = temp_store().await;
        for i in 0..5 {
            let msgs = vec![Message::new("user", format!("c{i}"))];
            store
                .save_conversation(&format!("c{i}"), None, &msgs, &[1], 600, 1.0)
                .await
                .unwrap();
            // updated_at has one-second resolution; make the order deterministic
            store.meta_set("tick", &i.to_string()).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        store.prune_conversations(2).await.unwrap();
        let left = store.list_conversations(10).await.unwrap();
        assert_eq!(left.len(), 2);
    }

    #[tokio::test]
    async fn the_request_log_keeps_the_newest_first() {
        let (store, _dir) = temp_store().await;
        for i in 0..3 {
            let mut record = RequestRecord {
                id: format!("r{i}"),
                at: 100 + i,
                route: "/v1/chat/completions".into(),
                status: 200,
                ..Default::default()
            };
            record.model = Some("glm-5.3-flash".into());
            store.insert_request(record).await.unwrap();
        }
        let rows = store.list_requests(10, 0).await.unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].id, "r2");
        let stats = store.stats().await.unwrap();
        assert_eq!(stats.requests, 3);
    }

    #[tokio::test]
    async fn calibration_moves_towards_the_observed_ratio() {
        let (store, _dir) = temp_store().await;
        assert!(store.model_ratio("m").await.unwrap().is_none());
        store.note_model_ratio("m", 150, 100).await.unwrap();
        let first = store.model_ratio("m").await.unwrap().unwrap();
        assert!((first - 1.5).abs() < 1e-9);
        store.note_model_ratio("m", 100, 100).await.unwrap();
        let second = store.model_ratio("m").await.unwrap().unwrap();
        assert!(second < first && second > 1.0);
        // nonsense samples are refused rather than folding in
        store.note_model_ratio("m", 100_000, 1).await.unwrap();
        assert!((store.model_ratio("m").await.unwrap().unwrap() - second).abs() < 1e-9);
    }
}
