//! SQLite storage, offline-first. Every synced row has `updated_at` (ms since
//! the epoch) and `deleted`, for last-write-wins sync (see `sync`).
//!
//! What is stored:
//! - `messages`: each bank or wallet SMS as its *parsed* fields (JSON of
//!   [`Parsed`]); the raw text is not kept.
//! - `txn_meta`: a category or note set by hand, per transaction id, and
//!   which earlier transactions it repays (see `settle`).
//! - `recipient_rules`: "always use this category for this recipient".
//! - `settings`: JSON values (`plans`, `settings`); keys starting with
//!   `local.` stay on this device. `name:<recipient key>` and
//!   `name:txn:<transaction id>` hold a name typed in for someone the
//!   messages don't name.
//! - `unrecognized` (this device only, never synced): messages from a known
//!   sender that mention money but match no rule, kept with their text so a
//!   new format can be added.
//!
//! Transactions aren't stored: they are worked out from the messages each
//! time ([`reconcile`]), so a better rule or a fixed bug applies to the past too.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{FixedOffset, TimeZone};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};

use crate::parse::{Kind, Outcome, Parsed, Parser, Sms};
use crate::receipt::Receipt;
use crate::reconcile::{names_only_a_bank, reconcile, txn_id, Flow, Txn};
use crate::settle::{self, Split, Suggestion};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS messages (
    id          TEXT PRIMARY KEY,      -- hash of sender, receive time and text
    received_at INTEGER NOT NULL,      -- ms since the epoch
    parsed      TEXT NOT NULL,         -- JSON of finco_core::Parsed
    updated_at  INTEGER NOT NULL,
    deleted     INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS txn_meta (
    id          TEXT PRIMARY KEY,      -- finco_core::Txn id
    category    TEXT,                  -- NULL: automatic
    note        TEXT,
    settles     TEXT,                  -- JSON list of txn ids this repays
    splits      TEXT,                  -- JSON list of {amount, category} parts
    flow        TEXT,                  -- 'external': not your own money moving, set by hand
    updated_at  INTEGER NOT NULL,
    deleted     INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS recipient_rules (
    key         TEXT PRIMARY KEY,      -- see recipient_key()
    category    TEXT NOT NULL,
    note        TEXT,                  -- given to their payments that have none
    updated_at  INTEGER NOT NULL,
    deleted     INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    updated_at  INTEGER NOT NULL,
    deleted     INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS unrecognized (
    id          TEXT PRIMARY KEY,
    sender      TEXT NOT NULL,
    body        TEXT NOT NULL,
    received_at INTEGER NOT NULL,
    reason      TEXT NOT NULL
);
"#;

/// `txn_meta.flow`: not your own money moving.
const FLOW_EXTERNAL: &str = "external";
/// `txn_meta.flow`: your own money moving, confirmed by hand.
const FLOW_OWN: &str = "own";

fn is_incoming(t: &Txn) -> bool {
    matches!(t.kind, Kind::TransferIn | Kind::Credit | Kind::Deposit)
}

/// Whether a transfer's message leaves out who was on the other side: no
/// name at all, or only a bank's or wallet's. Nothing about these is guessed
/// (no tag by amount); Review asks.
fn unknown_party(t: &Txn) -> bool {
    matches!(t.kind, Kind::TransferOut | Kind::TransferIn | Kind::Debit | Kind::Credit)
        && t.pair_id.is_none()
        && match t.flow {
            Flow::Spend | Flow::Income => true,
            // Money in "from Zemen Bank", guessed to be yours. Money out
            // is internal only when it went to your own number.
            Flow::Internal => is_incoming(t),
            Flow::Loan => false,
        }
        && t.counterparty.as_deref().is_none_or(names_only_a_bank)
}

/// The `settings` key of the name typed in for a transaction's other side:
/// per recipient when the message identifies one, else for it alone.
fn name_key(recipient: Option<&str>, id: &str) -> String {
    match recipient {
        Some(k) => format!("name:{k}"),
        None => format!("name:txn:{id}"),
    }
}

/// Undo the own-account guess for transactions marked by hand. Their other
/// leg, if paired, was guessed from the same wrong idea, so it goes back to
/// plain spending or income too.
fn unmark_own_transfers(txns: &mut [Txn], ids: &HashSet<String>) {
    let natural = |t: &Txn| match t.kind {
        Kind::TransferIn | Kind::Credit | Kind::Deposit => Flow::Income,
        _ => Flow::Spend,
    };
    for i in 0..txns.len() {
        if !ids.contains(&txns[i].id) || txns[i].flow != Flow::Internal {
            continue;
        }
        txns[i].flow = natural(&txns[i]);
        if let Some(other) = txns[i].pair_id.take() {
            if let Some(o) = txns.iter_mut().find(|o| o.id == other && o.flow == Flow::Internal) {
                o.flow = natural(o);
                o.pair_id = None;
            }
        }
    }
}

pub struct Store {
    pub(crate) conn: Connection,
}

pub(crate) fn stamp() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Messages are dated in Addis Ababa time.
pub fn tz() -> FixedOffset {
    FixedOffset::east_opt(3 * 3600).unwrap()
}

/// Stable id for one SMS, so reading the inbox twice stores it once.
pub fn message_id(sender: &str, received_ms: i64, body: &str) -> String {
    // FNV-1a, 64-bit: no need for a cryptographic hash here.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in sender.trim().bytes().chain(received_ms.to_le_bytes()).chain(body.bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// Who a payment went to, for learning categories: the account (or merchant
/// code), else the wallet's number, else the name; for a package, the number
/// it was for. A debit with no detail, or one that names only a bank or
/// wallet ("telebirr"), has no key: a rule for it would tag everyone paid
/// through that bank.
pub fn recipient_key(t: &Txn) -> Option<String> {
    if matches!(t.kind, Kind::Package | Kind::Airtime) {
        return t.target_number.as_ref().map(|n| format!("number:{n}"));
    }
    if let Some(a) = &t.counterparty_account {
        return Some(format!("{}:acct:{a}:{}", t.source, t.counterparty.as_deref().unwrap_or("").to_lowercase()));
    }
    if let (Kind::TransferOut, Some(n)) = (t.kind, &t.target_number) {
        return Some(format!("wallet:{n}"));
    }
    t.counterparty.as_ref().filter(|c| !names_only_a_bank(c)).map(|c| format!("{}:name:{}", t.source, c.to_lowercase()))
}

/// A transaction as the app shows it.
#[derive(Debug, Clone, Serialize)]
pub struct TxnView {
    #[serde(flatten)]
    pub txn: Txn,
    pub note: Option<String>,
    /// Ids of earlier transactions this one repays.
    pub settles: Vec<String>,
    /// Parts of a payment with their own category; the rest keeps the
    /// payment's category. See `settle::CASH_BACK`.
    pub splits: Vec<Split>,
    /// Paid back so far by later transactions.
    pub repaid: i64,
    /// What counts toward spending or income: the amount minus repayments,
    /// 0 for repayments, lent and borrowed money (and for transfers between
    /// your own accounts and loans, which never count).
    pub counted: i64,
    /// Set by hand: `external` (someone else's money, not a transfer
    /// between your own accounts) or `own`.
    pub whose: Option<String>,
    /// See [`recipient_key`]; worked out before any name typed in by hand.
    pub recipient: Option<String>,
    /// The messages don't say who was on the other side, and you haven't.
    pub unknown_party: bool,
    /// `counterparty` is a name typed in by hand.
    pub named: bool,
}

/// What happened to one incoming SMS.
#[derive(Debug, Clone, Serialize)]
pub struct Ingested {
    /// `parsed`, `duplicate`, `ignored`, `unrecognized` or `unknown_sender`.
    pub outcome: &'static str,
    /// The transaction it became, when it's spending with no category yet:
    /// the one to ask "what was this?" about.
    pub ask: Option<TxnView>,
    /// When it's money in that probably pays back an earlier payment: the
    /// money in, and that payment.
    pub repay: Option<(TxnView, Suggestion)>,
}

/// User settings the core needs (the app keeps more in the same JSON).
struct CoreSettings {
    own_numbers: Vec<String>,
    amount_rules: HashMap<i64, String>,
}

pub fn default_settings() -> Value {
    json!({
        "own_numbers": [],
        "amount_rules": { "1500": "transport", "2000": "transport", "2500": "transport", "5000": "transport" },
    })
}

pub fn default_plans() -> Value {
    json!({
        "salary": 0,
        "save_percent": 20,
        "bills": [
            { "id": "rent", "name": "Rent", "category": "rent", "amount": 0 },
            { "id": "electricity", "name": "Electricity", "category": "electricity", "amount": 0 },
        ],
        "bills_paid": {},
        "weekly": {},
        "goal": null,
    })
}

/// Shallow merge: keys missing from `stored` come from `defaults`.
fn with_defaults(stored: Option<Value>, defaults: Value) -> Value {
    let mut out = defaults;
    if let (Some(Value::Object(s)), Value::Object(o)) = (stored, &mut out) {
        for (k, v) in s {
            o.insert(k, v);
        }
    }
    out
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        // The UI, the SMS receiver and sync open it at the same time.
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA).context("creating schema")?;
        // Added after the first release.
        for (table, col) in [("txn_meta", "settles"), ("txn_meta", "splits"), ("txn_meta", "flow"), ("recipient_rules", "note")] {
            let has: bool = conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
                [table, col],
                |r| r.get::<_, i64>(0),
            )? > 0;
            if !has {
                conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {col} TEXT"))?;
            }
        }
        conn.execute_batch(&crate::sync::schema_sql()).context("creating sync tables")?;
        Ok(Self { conn })
    }

    /// Run `f` in one transaction.
    pub fn with_tx<T>(&self, f: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        let tx = self.conn.unchecked_transaction()?;
        let out = f(self)?;
        tx.commit()?;
        Ok(out)
    }

    // ── Messages ────────────────────────────────────────────────────────────

    /// Parse and store one SMS. Safe to call twice for the same message.
    pub fn ingest(&self, parser: &Parser, sender: &str, body: &str, received_ms: i64) -> Result<Ingested> {
        let received_at = tz().timestamp_millis_opt(received_ms).single().context("bad receive time")?;
        let id = message_id(sender, received_ms, body);
        let outcome = parser.parse(&Sms { sender, body, received_at });
        // Understood now (a rule was added since): no longer "not understood".
        if matches!(outcome, Outcome::Parsed(_) | Outcome::Ignored { .. }) {
            self.conn.execute("DELETE FROM unrecognized WHERE id = ?1", [&id])?;
        }
        let parsed = match outcome {
            Outcome::Parsed(p) => p,
            Outcome::Ignored { .. } => return Ok(Ingested { outcome: "ignored", ask: None, repay: None }),
            Outcome::UnknownSender => return Ok(Ingested { outcome: "unknown_sender", ask: None, repay: None }),
            Outcome::Unrecognized { reason } => {
                self.conn.execute(
                    "INSERT OR IGNORE INTO unrecognized (id, sender, body, received_at, reason) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![id, sender.trim(), body, received_ms, reason],
                )?;
                return Ok(Ingested { outcome: "unrecognized", ask: None, repay: None });
            }
        };
        let inserted = self.conn.execute(
            "INSERT OR IGNORE INTO messages (id, received_at, parsed, updated_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, received_ms, serde_json::to_string(&parsed)?, stamp()],
        )?;
        if inserted == 0 {
            return Ok(Ingested { outcome: "duplicate", ask: None, repay: None });
        }
        let want = txn_id(&parsed);
        let all = self.transactions()?;
        let Some(t) = all.iter().find(|t| t.txn.id == want) else {
            return Ok(Ingested { outcome: "parsed", ask: None, repay: None });
        };
        let ask = (t.txn.flow == Flow::Spend && t.txn.category.is_none()).then(|| t.clone());
        // Money in from a person: maybe someone paying you back.
        let repay = (t.txn.flow == Flow::Income && t.txn.kind == Kind::TransferIn)
            .then(|| settle::suggest(&all, t).into_iter().find(|s| s.likely))
            .flatten()
            .map(|s| (t.clone(), s));
        Ok(Ingested { outcome: "parsed", ask, repay })
    }

    /// Messages whose online receipt hasn't been looked up yet, newest
    /// first, with their id, at most `limit`.
    pub fn receipts_to_fetch(&self, limit: usize) -> Result<Vec<(String, Receipt)>> {
        let mut st = self.conn.prepare("SELECT id, parsed FROM messages WHERE deleted = 0 ORDER BY received_at DESC")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, json) = row?;
            let Ok(p) = serde_json::from_str::<Parsed>(&json) else { continue };
            if let Some(receipt) = crate::receipt::wanted(&p) {
                out.push((id, receipt));
                if out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Fill a message in from its receipt (`None`: the bank has no receipt
    /// for it; don't ask again). The change syncs like any other.
    pub fn apply_receipt(&self, message_id: &str, body: Option<&str>) -> Result<()> {
        let stored: String =
            self.conn.query_row("SELECT parsed FROM messages WHERE id = ?1", [message_id], |r| r.get(0))?;
        let mut p: Parsed = serde_json::from_str(&stored)?;
        match body {
            Some(b) => crate::receipt::apply(&mut p, b)?,
            None => p.receipt_checked = true,
        }
        self.conn.execute(
            "UPDATE messages SET parsed = ?2, updated_at = ?3 WHERE id = ?1",
            params![message_id, serde_json::to_string(&p)?, stamp()],
        )?;
        Ok(())
    }

    pub fn message_count(&self) -> Result<usize> {
        Ok(self.conn.query_row("SELECT COUNT(*) FROM messages WHERE deleted = 0", [], |r| r.get::<_, i64>(0))? as usize)
    }

    /// Messages that looked like money but matched no rule, newest first.
    pub fn unrecognized(&self) -> Result<Vec<Value>> {
        let mut st = self
            .conn
            .prepare("SELECT sender, body, received_at, reason FROM unrecognized ORDER BY received_at DESC LIMIT 200")?;
        let v = st
            .query_map([], |r| {
                Ok(json!({ "sender": r.get::<_, String>(0)?, "body": r.get::<_, String>(1)?,
                           "received_at": r.get::<_, i64>(2)?, "reason": r.get::<_, String>(3)? }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    fn parsed_messages(&self) -> Result<Vec<Parsed>> {
        let mut st = self.conn.prepare("SELECT parsed FROM messages WHERE deleted = 0")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        // A row from a newer app version with fields this one doesn't know
        // still parses; one that doesn't parse at all is skipped.
        Ok(rows.iter().filter_map(|s| serde_json::from_str(s).ok()).collect())
    }

    // ── Transactions ────────────────────────────────────────────────────────

    /// Every transaction, oldest first, with its category worked out: set by
    /// hand, else learned for its recipient, else automatic (packages, fees),
    /// else by exact amount.
    pub fn transactions(&self) -> Result<Vec<TxnView>> {
        let core = self.core_settings()?;
        let mut txns = reconcile(&self.parsed_messages()?, &core.own_numbers);

        type Meta = (Option<String>, Option<String>, Vec<String>, Vec<Split>);
        let mut meta: HashMap<String, Meta> = HashMap::new();
        let mut whose: HashMap<String, String> = HashMap::new();
        {
            let mut st =
                self.conn.prepare("SELECT id, category, note, settles, splits, flow FROM txn_meta WHERE deleted = 0")?;
            let rows = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })?;
            for row in rows {
                let (id, cat, note, settles, splits, flow) = row?;
                let settles = settles.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                let splits = splits.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                if let Some(f) = flow {
                    whose.insert(id.clone(), f);
                }
                meta.insert(id, (cat, note, settles, splits));
            }
        }
        let external = whose.iter().filter(|(_, f)| *f == FLOW_EXTERNAL).map(|(id, _)| id.clone()).collect();
        unmark_own_transfers(&mut txns, &external);
        let names: HashMap<String, String> = {
            let mut st = self.conn.prepare("SELECT key, value FROM settings WHERE deleted = 0 AND key LIKE 'name:%'")?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            v
        };
        let rules: HashMap<String, (String, Option<String>)> = {
            let mut st = self.conn.prepare("SELECT key, category, note FROM recipient_rules WHERE deleted = 0")?;
            let v = st.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?.collect::<rusqlite::Result<_>>()?;
            v
        };

        let mut out = Vec::with_capacity(txns.len());
        for mut t in txns.drain(..) {
            let (manual, note, settles, splits) = meta.remove(&t.id).unwrap_or_default();
            let recipient = recipient_key(&t);
            let whose = whose.remove(&t.id);
            let own = whose.as_deref() == Some(FLOW_OWN);
            if own && t.pair_id.is_none() && matches!(t.flow, Flow::Spend | Flow::Income) {
                t.flow = Flow::Internal;
            }
            let mut unknown = unknown_party(&t) && !own;
            let name = unknown.then(|| names.get(&name_key(recipient.as_deref(), &t.id))).flatten();
            if let Some(name) = name {
                // Someone else sent it, so it wasn't your own money moving.
                if t.flow == Flow::Internal {
                    t.flow = Flow::Income;
                }
                // Keep which bank it went through.
                if t.description.is_none() {
                    t.description = t.counterparty.take();
                }
                t.counterparty = Some(name.clone());
                unknown = false;
            }
            let rule = recipient.as_ref().filter(|_| t.flow == Flow::Spend).and_then(|k| rules.get(k));
            // The rule's note goes with its category: not onto a payment
            // tagged as something else by hand.
            let note = note.or_else(|| {
                rule.filter(|(cat, _)| manual.as_ref().is_none_or(|m| m == cat)).and_then(|(_, n)| n.clone())
            });
            let learned = rule.map(|(cat, _)| cat.clone());
            let by_amount = (t.flow == Flow::Spend && t.kind == Kind::TransferOut && !unknown)
                .then(|| core.amount_rules.get(&t.amount).cloned())
                .flatten();
            t.category = manual.or(learned).or(t.category.take()).or(by_amount);
            out.push(TxnView {
                txn: t,
                note,
                settles,
                splits,
                repaid: 0,
                counted: 0,
                whose,
                recipient,
                unknown_party: unknown,
                named: name.is_some(),
            });
        }
        settle::apply(&mut out);
        Ok(out)
    }

    /// Set a transaction's category (None: back to automatic). With
    /// `remember`, untagged and future payments to the same recipient get it
    /// too; ones already tagged keep what they have. Returns how many other
    /// untagged transactions got tagged.
    pub fn categorize(&self, id: &str, category: Option<&str>, remember: bool) -> Result<usize> {
        let before = self.transactions()?;
        let untagged: HashSet<&str> =
            before.iter().filter(|t| t.txn.category.is_none() && t.txn.id != id).map(|t| t.txn.id.as_str()).collect();
        let this = before.iter().find(|t| t.txn.id == id);
        let key = this.and_then(|t| t.recipient.clone());
        let note = this.and_then(|t| t.note.clone());
        let now = stamp();
        self.with_tx(|s| {
            s.conn.execute(
                "INSERT INTO txn_meta (id, category, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET category = excluded.category, updated_at = excluded.updated_at, deleted = 0",
                params![id, category, now],
            )?;
            if let (true, Some(key), Some(cat)) = (remember, &key, category) {
                s.keep_tagged(&before, id, key, cat, note.as_deref())?;
                s.remember(key, cat, note.as_deref())?;
            }
            Ok(())
        })?;
        let after = self.transactions()?;
        Ok(after.iter().filter(|t| untagged.contains(t.txn.id.as_str()) && t.txn.category.is_some()).count())
    }

    /// Say whose money a transfer was: `external` (someone else's) or `own`
    /// (between your own accounts); `None`: back to automatic. A credit
    /// "from Zemen Bank" can be a friend's Zemen account, not yours.
    pub fn set_whose(&self, id: &str, whose: Option<&str>) -> Result<()> {
        anyhow::ensure!(matches!(whose, None | Some(FLOW_EXTERNAL | FLOW_OWN)), "unknown owner {whose:?}");
        self.conn.execute(
            "INSERT INTO txn_meta (id, flow, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET flow = excluded.flow, updated_at = excluded.updated_at, deleted = 0",
            params![id, whose, stamp()],
        )?;
        Ok(())
    }

    /// Name who was on the other side of a transaction its message doesn't
    /// name (empty: forget the name). A wallet number or account keeps the
    /// name for all its payments; otherwise it's for this transaction alone.
    pub fn set_party(&self, id: &str, name: &str) -> Result<()> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let all = self.transactions()?;
        let t = all.iter().find(|t| t.txn.id == id).context("no such transaction")?;
        anyhow::ensure!(t.unknown_party || t.named, "the message already says who this was");
        let key = name_key(t.recipient.as_deref(), id);
        if name.is_empty() {
            self.conn.execute("UPDATE settings SET deleted = 1, updated_at = ?2 WHERE key = ?1", params![key, stamp()])?;
            return Ok(());
        }
        self.set_setting(&key, &name)
    }

    /// Record that `repay_id` pays back `settles` (empty: it pays back nothing).
    pub fn link(&self, repay_id: &str, settles: &[String]) -> Result<()> {
        let value = (!settles.is_empty()).then(|| serde_json::to_string(settles)).transpose()?;
        self.conn.execute(
            "INSERT INTO txn_meta (id, settles, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET settles = excluded.settles, updated_at = excluded.updated_at, deleted = 0",
            params![repay_id, value, stamp()],
        )?;
        Ok(())
    }

    /// Set exactly which repayments (money in) pay back `payment_id`: the
    /// link is kept on each repayment, so this adds or removes the payment
    /// in their lists and leaves their other links alone.
    pub fn set_repaid_by(&self, payment_id: &str, repay_ids: &[String]) -> Result<()> {
        let all = self.transactions()?;
        self.with_tx(|s| {
            for t in &all {
                let has = t.settles.iter().any(|x| x == payment_id);
                let want = repay_ids.contains(&t.txn.id);
                if has == want || t.txn.id == payment_id {
                    continue;
                }
                let mut list = t.settles.clone();
                if want {
                    list.push(payment_id.to_string());
                } else {
                    list.retain(|x| x != payment_id);
                }
                s.link(&t.txn.id, &list)?;
            }
            Ok(())
        })
    }

    /// Split a payment into parts (empty: one piece again).
    pub fn set_splits(&self, id: &str, splits: &[Split]) -> Result<()> {
        let parts: Vec<Split> = splits
            .iter()
            .filter(|p| p.amount > 0)
            .map(|p| Split { note: p.note.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(String::from), ..p.clone() })
            .collect();
        let value = (!parts.is_empty()).then(|| serde_json::to_string(&parts)).transpose()?;
        self.conn.execute(
            "INSERT INTO txn_meta (id, splits, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET splits = excluded.splits, updated_at = excluded.updated_at, deleted = 0",
            params![id, value, stamp()],
        )?;
        Ok(())
    }

    /// What a transaction might pay back, best first.
    pub fn suggest(&self, repay_id: &str) -> Result<Vec<Suggestion>> {
        let all = self.transactions()?;
        let Some(r) = all.iter().find(|t| t.txn.id == repay_id) else { return Ok(Vec::new()) };
        Ok(settle::suggest(&all, r))
    }

    /// Set a transaction's note. With `remember`, its recipient's other
    /// payments without a note of their own get it too, along with its
    /// category (a payment with no category or recipient remembers nothing).
    pub fn set_note(&self, id: &str, note: &str, remember: bool) -> Result<()> {
        let note = Some(note.trim()).filter(|n| !n.is_empty());
        let before = if remember { self.transactions()? } else { Vec::new() };
        let rule = before
            .iter()
            .find(|t| t.txn.id == id && t.txn.flow == Flow::Spend)
            .and_then(|t| Some((t.recipient.clone()?, t.txn.category.clone()?)));
        self.with_tx(|s| {
            s.conn.execute(
                "INSERT INTO txn_meta (id, note, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET note = excluded.note, updated_at = excluded.updated_at, deleted = 0",
                params![id, note, stamp()],
            )?;
            if let Some((key, cat)) = &rule {
                s.keep_tagged(&before, id, key, cat, note)?;
                s.remember(key, cat, note)?;
            }
            Ok(())
        })
    }

    /// Before a rule for `key` is added or changed: payments that already
    /// have a category from a rule keep it, and their note, as if set by
    /// hand. A rule only ever tags what is untagged, never rewrites history.
    fn keep_tagged(&self, before: &[TxnView], id: &str, key: &str, category: &str, note: Option<&str>) -> Result<()> {
        for t in before {
            if t.txn.id == id || t.txn.flow != Flow::Spend || t.recipient.as_deref() != Some(key) {
                continue;
            }
            let Some(cat) = t.txn.category.as_deref() else { continue };
            if cat == category && (t.note.is_none() || t.note.as_deref() == note) {
                continue;
            }
            self.conn.execute(
                "INSERT INTO txn_meta (id, category, note, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET category = COALESCE(category, excluded.category),
                     note = COALESCE(note, excluded.note), updated_at = excluded.updated_at, deleted = 0",
                params![t.txn.id, cat, t.note, stamp()],
            )?;
        }
        Ok(())
    }

    /// "Payments to `key` are `category`, noted `note`."
    fn remember(&self, key: &str, category: &str, note: Option<&str>) -> Result<()> {
        self.conn.execute(
            "INSERT INTO recipient_rules (key, category, note, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET category = excluded.category, note = excluded.note,
                 updated_at = excluded.updated_at, deleted = 0",
            params![key, category, note, stamp()],
        )?;
        Ok(())
    }

    // ── Settings ────────────────────────────────────────────────────────────

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM settings WHERE key = ?1 AND deleted = 0", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at, deleted = 0",
            params![key, value, stamp()],
        )?;
        Ok(())
    }

    fn json_setting(&self, key: &str, defaults: Value) -> Result<Value> {
        let stored = self.setting(key)?.and_then(|s| serde_json::from_str(&s).ok());
        Ok(with_defaults(stored, defaults))
    }

    /// The app's settings JSON (`own_numbers`, `amount_rules`, …).
    pub fn settings(&self) -> Result<Value> {
        self.json_setting("settings", default_settings())
    }

    pub fn save_settings(&self, v: &Value) -> Result<()> {
        self.set_setting("settings", &v.to_string())
    }

    /// The budget plan JSON (salary, bills, weekly limits, goal).
    pub fn plans(&self) -> Result<Value> {
        self.json_setting("plans", default_plans())
    }

    pub fn save_plans(&self, v: &Value) -> Result<()> {
        self.set_setting("plans", &v.to_string())
    }

    fn core_settings(&self) -> Result<CoreSettings> {
        let s = self.settings()?;
        let own_numbers = s["own_numbers"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).map(crate::parse::norm_phone).collect())
            .unwrap_or_default();
        let amount_rules = s["amount_rules"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        Ok(CoreSettings { own_numbers, amount_rules })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "0911223344";

    fn store() -> (Store, Parser) {
        let s = Store::open_in_memory().unwrap();
        s.save_settings(&json!({ "own_numbers": [OWN], "amount_rules": { "1500": "transport" } })).unwrap();
        (s, Parser::with_defaults().unwrap())
    }

    fn transfer(name: &str, amount: &str, minute: u32) -> String {
        format!(
            "Dear Abebe \nYou have transferred ETB {amount} to {name} (2519****8470) on 02/10/2026 19:{minute:02}:59. \
             Your transaction number is DJ21AAAA{minute:02}. The service fee is  ETB 0.87 and  15% VAT on the service fee is ETB 0.13. \
             Your current E-Money Account  balance is ETB 2,791.06."
        )
    }

    const T0: i64 = 1_791_000_000_000;

    #[test]
    fn ingest_asks_about_new_spending_once() {
        let (s, p) = store();
        let body = transfer("Kebede Alemu", "300.00", 1);
        let first = s.ingest(&p, "127", &body, T0).unwrap();
        assert_eq!(first.outcome, "parsed");
        assert_eq!(first.ask.unwrap().txn.amount, 30000);
        assert_eq!(s.ingest(&p, "127", &body, T0).unwrap().outcome, "duplicate");
        assert_eq!(s.message_count().unwrap(), 1);
    }

    #[test]
    fn amount_rule_tags_without_asking() {
        let (s, p) = store();
        let r = s.ingest(&p, "127", &transfer("Taxi Driver", "15.00", 2), T0).unwrap();
        assert!(r.ask.is_none());
        assert_eq!(s.transactions().unwrap()[0].txn.category.as_deref(), Some("transport"));
    }

    #[test]
    fn remembering_a_recipient_tags_the_others() {
        let (s, p) = store();
        for m in 1..=3 {
            s.ingest(&p, "127", &transfer("Kebede Alemu", "300.00", m), T0 + m as i64).unwrap();
        }
        let id = s.transactions().unwrap()[0].txn.id.clone();
        assert_eq!(s.categorize(&id, Some("family"), true).unwrap(), 2);
        assert!(s.transactions().unwrap().iter().all(|t| t.txn.category.as_deref() == Some("family")));
        // The next one is tagged on arrival, so nothing to ask.
        assert!(s.ingest(&p, "127", &transfer("Kebede Alemu", "300.00", 9), T0 + 9).unwrap().ask.is_none());
    }

    #[test]
    fn a_remembered_note_goes_with_the_category() {
        let (s, p) = store();
        for m in 1..=3 {
            s.ingest(&p, "127", &transfer("Kebede Alemu", "300.00", m), T0 + m as i64).unwrap();
        }
        let ids: Vec<String> = s.transactions().unwrap().iter().map(|t| t.txn.id.clone()).collect();
        s.categorize(&ids[0], Some("groceries"), true).unwrap();
        s.set_note(&ids[0], "vegetables", true).unwrap();
        // One with its own note, one tagged as something else by hand.
        s.set_note(&ids[1], "eggs", false).unwrap();
        s.categorize(&ids[2], Some("family"), false).unwrap();
        let next = s.ingest(&p, "127", &transfer("Kebede Alemu", "300.00", 9), T0 + 9).unwrap();
        assert!(next.ask.is_none());
        let notes: Vec<_> = s.transactions().unwrap().iter().map(|t| t.note.clone()).collect();
        assert_eq!(notes, [Some("vegetables".into()), Some("eggs".into()), None, Some("vegetables".into())]);
        // Without "remember" the note stays on that one payment.
        s.set_note(&ids[0], "fruit", false).unwrap();
        assert_eq!(s.transactions().unwrap()[3].note.as_deref(), Some("vegetables"));
    }

    #[test]
    fn hand_set_category_beats_rules() {
        let (s, p) = store();
        s.ingest(&p, "127", &transfer("Friend", "15.00", 3), T0).unwrap();
        let id = s.transactions().unwrap()[0].txn.id.clone();
        s.categorize(&id, Some("friends"), false).unwrap();
        assert_eq!(s.transactions().unwrap()[0].txn.category.as_deref(), Some("friends"));
        s.categorize(&id, None, false).unwrap();
        assert_eq!(s.transactions().unwrap()[0].txn.category.as_deref(), Some("transport"));
    }

    #[test]
    fn unrecognized_keeps_text_locally() {
        let (s, p) = store();
        let r = s.ingest(&p, "127", "Dear Abebe You have withdrawn ETB 500.00 from agent 1 on 01/11/2026.", T0).unwrap();
        assert_eq!(r.outcome, "unrecognized");
        assert_eq!(s.unrecognized().unwrap().len(), 1);
        assert_eq!(s.message_count().unwrap(), 0);
    }

    #[test]
    fn a_new_rule_clears_the_not_understood_list() {
        let (s, p) = store();
        let body = "Dear Abebe You have withdrawn ETB 500.00 from agent 1 on 01/11/2026.";
        s.ingest(&p, "127", body, T0).unwrap();
        let mut rules = crate::RuleSet::from_toml(crate::parse::DEFAULT_RULES).unwrap();
        rules.rules.push(crate::Rule {
            id: "telebirr.withdraw".into(),
            source: "telebirr".into(),
            senders: vec!["127".into()],
            kind: Kind::Debit,
            priority: 0,
            pattern: "You have withdrawn ETB {amount}".into(),
            extract: vec![],
            date_format: None,
            counterparty: None,
            description: None,
        });
        let newer = Parser::new(rules).unwrap();
        assert_eq!(s.ingest(&newer, "127", body, T0).unwrap().outcome, "parsed");
        assert!(s.unrecognized().unwrap().is_empty());
    }

    #[test]
    fn settings_fill_in_defaults() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.plans().unwrap()["save_percent"], 20);
        s.save_plans(&json!({ "salary": 6000000 })).unwrap();
        let p = s.plans().unwrap();
        assert_eq!((p["salary"].as_i64(), p["save_percent"].as_i64()), (Some(6000000), Some(20)));
    }

    fn received(name: &str, amount: &str, minute: u32) -> String {
        format!(
            "Dear Abebe \nYou have received ETB {amount} from {name}(2519****8470)  on 02/10/2026 19:{minute:02}:30. \
             Your transaction number is DJIN{minute:06}. Your current E-Money Account balance is ETB 665.16."
        )
    }

    fn view<'a>(all: &'a [TxnView], amount: i64) -> &'a TxnView {
        all.iter().find(|t| t.txn.amount == amount).unwrap()
    }

    #[test]
    fn split_bill_counts_only_my_share() {
        let (s, p) = store();
        s.ingest(&p, "127", &transfer("Cafe Owner", "600.00", 1), T0).unwrap();
        let r1 = s.ingest(&p, "127", &received("Kebede Alemu", "200.00", 5), T0 + 1).unwrap();
        // A different person paying: not "likely" (no payment to them).
        assert!(r1.repay.is_none());
        let all = s.transactions().unwrap();
        let (pay, back) = (view(&all, 60000).txn.id.clone(), view(&all, 20000).txn.id.clone());
        s.link(&back, &[pay.clone()]).unwrap();
        let all = s.transactions().unwrap();
        assert_eq!((view(&all, 60000).counted, view(&all, 60000).repaid), (40000, 20000));
        assert_eq!(view(&all, 20000).counted, 0, "the share coming back isn't income");
        // Unlinking restores both.
        s.link(&back, &[]).unwrap();
        let all = s.transactions().unwrap();
        assert_eq!((view(&all, 60000).counted, view(&all, 20000).counted), (60000, 20000));
    }

    #[test]
    fn lent_is_not_spending_and_repayment_is_suggested() {
        let (s, p) = store();
        s.ingest(&p, "127", &transfer("Kebede Alemu", "500.00", 1), T0).unwrap();
        let pay = s.transactions().unwrap()[0].txn.id.clone();
        s.categorize(&pay, Some(settle::LENT), false).unwrap();
        assert_eq!(s.transactions().unwrap()[0].counted, 0);

        let r = s.ingest(&p, "127", &received("Kebede Alemu", "500.00", 9), T0 + 1).unwrap();
        let (back, sugg) = r.repay.expect("same person, same amount: likely");
        assert_eq!(sugg.txn.txn.id, pay);
        s.link(&back.txn.id, &[pay.clone()]).unwrap();
        let all = s.transactions().unwrap();
        assert_eq!(view(&all, 50000 + 0).repaid, 50000);
        assert!(all.iter().all(|t| t.counted == 0), "lent and repaid: nothing counts");
    }

    #[test]
    fn written_off_loan_becomes_spending() {
        let (s, p) = store();
        s.ingest(&p, "127", &transfer("Kebede Alemu", "500.00", 1), T0).unwrap();
        let pay = s.transactions().unwrap()[0].txn.id.clone();
        s.categorize(&pay, Some(settle::LENT), false).unwrap();
        s.categorize(&pay, Some("written_off"), false).unwrap();
        assert_eq!(s.transactions().unwrap()[0].counted, 50000);
    }

    #[test]
    fn borrowed_and_paid_back_cancel_out() {
        let (s, p) = store();
        s.ingest(&p, "127", &received("Kebede Alemu", "1,000.00", 1), T0).unwrap();
        let loan = s.transactions().unwrap()[0].txn.id.clone();
        s.categorize(&loan, Some(settle::BORROWED), false).unwrap();
        s.ingest(&p, "127", &transfer("Kebede Alemu", "1,000.00", 30), T0 + 1).unwrap();
        let all = s.transactions().unwrap();
        let back = all.iter().find(|t| t.txn.flow == Flow::Spend).unwrap().txn.id.clone();
        let sugg = s.suggest(&back).unwrap();
        assert_eq!(sugg[0].txn.txn.id, loan);
        s.link(&back, &[loan]).unwrap();
        assert!(s.transactions().unwrap().iter().all(|t| t.counted == 0));
    }

    #[test]
    fn money_sent_before_the_bill_can_settle_it() {
        // Two friends send their share, then you pay the whole bill.
        let (s, p) = store();
        s.ingest(&p, "127", &received("Kebede Alemu", "500.00", 1), T0).unwrap();
        s.ingest(&p, "127", &transfer("Abebe Bekele", "1,500.00", 2), T0 + 1).unwrap();
        let all = s.transactions().unwrap();
        let back = all.iter().find(|t| t.txn.flow == Flow::Income).unwrap().txn.id.clone();
        let bill = all.iter().find(|t| t.txn.flow == Flow::Spend).unwrap().txn.id.clone();
        assert!(s.suggest(&back).unwrap().iter().any(|x| x.txn.txn.id == bill));
        s.link(&back, &[bill.clone()]).unwrap();
        let after = s.transactions().unwrap();
        assert_eq!(after.iter().find(|t| t.txn.id == bill).unwrap().counted, 100000);
    }

    #[test]
    fn cash_paid_back_is_split_off_and_not_counted() {
        // Paid 2,000; a friend sent 200 back; others gave 1,000 in cash.
        let (s, p) = store();
        s.ingest(&p, "127", &transfer("Abebe Bekele", "2,000.00", 1), T0).unwrap();
        s.ingest(&p, "127", &received("Kebede Alemu", "200.00", 2), T0 + 1).unwrap();
        let all = s.transactions().unwrap();
        let bill = all.iter().find(|t| t.txn.flow == Flow::Spend).unwrap().txn.id.clone();
        let back = all.iter().find(|t| t.txn.flow == Flow::Income).unwrap().txn.id.clone();
        s.link(&back, &[bill.clone()]).unwrap();
        let parts = [
            Split { amount: 100000, category: settle::CASH_BACK.into(), note: None },
            Split { amount: 30000, category: "transport".into(), note: Some("taxi home".into()) },
        ];
        s.set_splits(&bill, &parts).unwrap();
        let t = s.transactions().unwrap().into_iter().find(|t| t.txn.id == bill).unwrap();
        assert_eq!(t.counted, 80000);
        assert_eq!(t.splits, parts);
        s.set_splits(&bill, &[]).unwrap();
        let t = s.transactions().unwrap().into_iter().find(|t| t.txn.id == bill).unwrap();
        assert_eq!((t.counted, t.splits.len()), (180000, 0));
    }

    #[test]
    fn several_credits_pay_back_one_payment_and_share_out() {
        let (s, p) = store();
        s.ingest(&p, "127", &transfer("Abebe Bekele", "2,000.00", 1), T0).unwrap();
        s.ingest(&p, "127", &received("Kebede Alemu", "500.00", 2), T0 + 1).unwrap();
        s.ingest(&p, "127", &received("Almaz Tesfaye", "700.00", 3), T0 + 2).unwrap();
        let all = s.transactions().unwrap();
        let bill = all.iter().find(|t| t.txn.flow == Flow::Spend).unwrap().txn.id.clone();
        let ins: Vec<String> = all.iter().filter(|t| t.txn.flow == Flow::Income).map(|t| t.txn.id.clone()).collect();
        s.set_repaid_by(&bill, &ins).unwrap();
        let get = |id: &str| s.transactions().unwrap().into_iter().find(|t| t.txn.id == id).unwrap();
        assert_eq!((get(&bill).repaid, get(&bill).counted), (120000, 80000));
        assert!(ins.iter().all(|i| get(i).counted == 0));
        // Unticking one leaves the other linked.
        s.set_repaid_by(&bill, &ins[..1]).unwrap();
        assert_eq!(get(&bill).repaid, get(&ins[0]).txn.amount);
        assert!(get(&ins[1]).settles.is_empty());
    }

    #[test]
    fn one_credit_over_two_payments_is_shared_not_counted_twice() {
        let (s, p) = store();
        s.ingest(&p, "127", &transfer("Abebe Bekele", "300.00", 1), T0).unwrap();
        s.ingest(&p, "127", &transfer("Abebe Bekele", "400.00", 2), T0 + 1).unwrap();
        s.ingest(&p, "127", &received("Kebede Alemu", "500.00", 3), T0 + 2).unwrap();
        let all = s.transactions().unwrap();
        let (a, b) = (view(&all, 30000).txn.id.clone(), view(&all, 40000).txn.id.clone());
        let back = view(&all, 50000).txn.id.clone();
        s.link(&back, &[a.clone(), b.clone()]).unwrap();
        let all = s.transactions().unwrap();
        assert_eq!(view(&all, 30000).counted, 0);
        assert_eq!(view(&all, 40000).counted, 20000);
    }

    #[test]
    fn old_database_gets_the_settles_column() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE txn_meta (id TEXT PRIMARY KEY, category TEXT, note TEXT, updated_at INTEGER NOT NULL, deleted INTEGER NOT NULL DEFAULT 0)").unwrap();
        conn.execute_batch("CREATE TABLE recipient_rules (key TEXT PRIMARY KEY, category TEXT NOT NULL, updated_at INTEGER NOT NULL, deleted INTEGER NOT NULL DEFAULT 0)").unwrap();
        let s = Store::init(conn).unwrap();
        s.link("x", &["y".to_string()]).unwrap();
        s.remember("k", "food", Some("lunch")).unwrap();
    }

    #[test]
    fn cbe_receipt_turns_a_debit_into_an_own_account_transfer() {
        let (s, p) = store();
        let debit = "Dear Abebe A debit transaction of ETB 500.00 has occurred on your account 1********4321. \
                     Your current balance is ETB 984.42. https://mbreciept.cbe.com.et/v2-aaaaaaaaaaaaaaaaaaaa";
        s.ingest(&p, "CBE", debit, T0).unwrap();
        assert_eq!(s.transactions().unwrap()[0].txn.flow, Flow::Spend);
        let todo = s.receipts_to_fetch(10).unwrap();
        assert_eq!(todo.len(), 1);
        assert_eq!(todo[0].1, Receipt::Cbe("v2-aaaaaaaaaaaaaaaaaaaa".into()));
        let receipt = format!(r#"{{"creditAccountHolder":"Tele Birr Settlement Account","description":"TeleB{OWN}"}}"#);
        s.apply_receipt(&todo[0].0, Some(&receipt)).unwrap();
        let t = &s.transactions().unwrap()[0].txn;
        assert_eq!((t.flow, t.kind), (Flow::Internal, Kind::TransferOut));
        assert!(s.receipts_to_fetch(10).unwrap().is_empty(), "fetched once");
    }

    #[test]
    fn a_credit_from_your_bank_can_be_marked_as_someone_elses() {
        let (s, p) = store();
        // A Zemen message shows you bank there, so a telebirr credit "from
        // Zemen Bank" looks like your own money.
        let zemen = "Dear Customer your Account 131xxxxxxxx5678 has been debited with ETB 3000 to telebirr wallet 0911223344 \
                     with reference 131ETTB260000001 on 23-Oct-2026. Your Current Balance is ETB 26172.78.";
        s.ingest(&p, "Zemen Bank", zemen, T0).unwrap();
        let from_zemen = "Dear Abebe,\nYou have received  ETB 1,500.00 by transaction number DJN2FFFFF2 on 2026-10-24 09:14:45 \
                          from Zemen Bank to your telebirr Account 251911223344 - Abebe Kebede Tesfaye. Your current balance is ETB 3,000.00.";
        s.ingest(&p, "127", from_zemen, T0 + 86_400_000).unwrap();
        let find = |s: &Store| s.transactions().unwrap().into_iter().find(|t| t.txn.amount == 150000).unwrap();
        let t = find(&s);
        assert_eq!(t.txn.flow, Flow::Internal);
        assert!(t.unknown_party, "only a guess: Review asks");
        s.set_whose(&t.txn.id, Some("external")).unwrap();
        let t = find(&s);
        assert_eq!((t.txn.flow, t.whose.as_deref(), t.counted), (Flow::Income, Some("external"), 150000));
        s.set_whose(&t.txn.id, None).unwrap();
        assert_eq!(find(&s).txn.flow, Flow::Internal);

        // Confirmed as your own: settled, nothing left to ask.
        s.set_whose(&t.txn.id, Some("own")).unwrap();
        let t = find(&s);
        assert_eq!((t.txn.flow, t.unknown_party), (Flow::Internal, false));
        s.set_whose(&t.txn.id, None).unwrap();

        // Naming the sender makes it income from them, for this one only.
        s.set_party(&t.txn.id, " Hana  Bekele ").unwrap();
        let t = find(&s);
        assert_eq!((t.txn.flow, t.counted, t.unknown_party), (Flow::Income, 150000, false));
        assert_eq!(t.txn.counterparty.as_deref(), Some("Hana Bekele"));
        assert_eq!(t.txn.description.as_deref(), Some("Zemen Bank"));
        s.set_party(&t.txn.id, "").unwrap();
        assert!(find(&s).unknown_party);
    }

    fn to_wallet(number: &str, amount: &str, n: u32) -> String {
        format!(
            "Dear Customer your Account 131xxxxxxxx5678 has been debited with ETB {amount} to telebirr wallet {number}              with reference 131ETTB2600000{n:02} on 23-Oct-2026. Your Current Balance is ETB 26172.78."
        )
    }

    #[test]
    fn a_wallet_rule_covers_that_number_only() {
        let (s, p) = store();
        for (i, (number, amount)) in [("0922000001", "220"), ("0922000001", "230"), ("0933000002", "500")].iter().enumerate() {
            s.ingest(&p, "Zemen Bank", &to_wallet(number, amount, i as u32), T0 + i as i64 * 3_600_000).unwrap();
        }
        // The rule older versions saved, which covered every wallet.
        s.remember("zemen:name:telebirr", "groceries", Some("Spice")).unwrap();
        let cats = |s: &Store| s.transactions().unwrap().iter().map(|t| t.txn.category.clone()).collect::<Vec<_>>();
        assert_eq!(cats(&s), [None, None, None]);

        let all = s.transactions().unwrap();
        assert!(all.iter().all(|t| t.unknown_party));
        assert_eq!(s.categorize(&all[0].txn.id, Some("groceries"), true).unwrap(), 1);
        assert_eq!(cats(&s), [Some("groceries".into()), Some("groceries".into()), None]);

        // A name goes with the number, and the rule still applies after it.
        s.set_party(&all[0].txn.id, "Hana Bekele").unwrap();
        let all = s.transactions().unwrap();
        assert_eq!(all[1].txn.counterparty.as_deref(), Some("Hana Bekele"));
        assert_eq!(all[1].txn.category.as_deref(), Some("groceries"));
        assert_eq!(all[2].txn.counterparty.as_deref(), Some("telebirr"));
    }

    #[test]
    fn payments_to_nobody_known_are_not_tagged_by_amount() {
        let (s, p) = store();
        s.ingest(&p, "Zemen Bank", &to_wallet("0922000001", "15", 1), T0).unwrap();
        let t = s.transactions().unwrap().remove(0);
        assert_eq!((t.txn.category, t.unknown_party), (None, true));
        s.set_party(&t.txn.id, "Taxi").unwrap();
        assert_eq!(s.transactions().unwrap()[0].txn.category.as_deref(), Some("transport"));
    }

    #[test]
    fn a_changed_rule_leaves_tagged_payments_alone() {
        let (s, p) = store();
        for m in 1..=3 {
            s.ingest(&p, "127", &transfer("Kebede Alemu", "300.00", m), T0 + m as i64).unwrap();
        }
        let ids: Vec<String> = s.transactions().unwrap().iter().map(|t| t.txn.id.clone()).collect();
        s.set_note(&ids[0], "lunch", false).unwrap();
        s.categorize(&ids[0], Some("food"), true).unwrap();
        // Tagged by the rule, then the rule changes.
        s.set_note(&ids[2], "soap", false).unwrap();
        s.categorize(&ids[2], Some("shopping"), true).unwrap();
        s.ingest(&p, "127", &transfer("Kebede Alemu", "300.00", 9), T0 + 9).unwrap();
        let got: Vec<_> = s.transactions().unwrap().iter().map(|t| (t.txn.category.clone().unwrap(), t.note.clone().unwrap())).collect();
        let want = |c: &str, n: &str| (c.to_string(), n.to_string());
        assert_eq!(got, [want("food", "lunch"), want("food", "lunch"), want("shopping", "soap"), want("shopping", "soap")]);
    }

    #[test]
    fn a_new_rule_leaves_payments_tagged_by_amount_alone() {
        let (s, p) = store();
        s.ingest(&p, "127", &transfer("Kebede Alemu", "15.00", 1), T0).unwrap();
        s.ingest(&p, "127", &transfer("Kebede Alemu", "300.00", 2), T0 + 1).unwrap();
        let id = view(&s.transactions().unwrap(), 30000).txn.id.clone();
        s.categorize(&id, Some("food"), true).unwrap();
        assert_eq!(view(&s.transactions().unwrap(), 1500).txn.category.as_deref(), Some("transport"));
    }

    #[test]
    fn notes() {
        let (s, p) = store();
        s.ingest(&p, "127", &transfer("Kebede Alemu", "300.00", 4), T0).unwrap();
        let id = s.transactions().unwrap()[0].txn.id.clone();
        s.set_note(&id, " lunch ", false).unwrap();
        assert_eq!(s.transactions().unwrap()[0].note.as_deref(), Some("lunch"));
    }
}
