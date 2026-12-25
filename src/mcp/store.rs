//! What the connector keeps in `moi.db`: apps, grants, tokens, plans, approvals, windows, jobs, calls,
//! passkeys, the PIN and the pages' sign-ins.
//!
//! Spec: ARCHITECTURE.md § The connector (Where it keeps things). Every secret is kept as its
//! SHA-256 ([`hash`]), the PIN as its Argon2id hash.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::Error;
use crate::host::Host;
use crate::state::db::Db;

fn err(e: rusqlite::Error) -> Error {
    Error::Db(e.to_string())
}

/// The SHA-256 of a secret, hex: how it is kept.
#[must_use]
pub fn hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// A new random id or secret: `bytes` random bytes, base64url.
///
/// # Errors
/// When the machine gives no random bytes.
pub fn random(host: &dyn Host, bytes: usize) -> Result<String, Error> {
    let raw = host.random_bytes(bytes).map_err(|e| Error::host("no random bytes", e))?;
    Ok(super::b64::url(&raw))
}

/// Now, in unix seconds.
pub fn now(host: &dyn Host) -> i64 {
    crate::host::unix_seconds(host.now())
}

/// What a grant lets a session do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Read,
    Plan,
    Write,
    Exec,
}

impl Level {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "read" => Self::Read,
            "plan" => Self::Plan,
            "write" => Self::Write,
            "exec" => Self::Exec,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Plan => "plan",
            Self::Write => "write",
            Self::Exec => "exec",
        }
    }

    /// What it may do, in the words of the sign-in page.
    pub fn says(self) -> &'static str {
        match self {
            Self::Read => "Look at everything moi shows, secrets masked. Nothing changes.",
            Self::Plan => "Read, and plan any change without making it.",
            Self::Write => "Apply plans of moi's own commands. Removals, root and secrets still wait for you.",
            Self::Exec => {
                "Anything, as root. On the real server, each command waits for you outside a window you open."
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Grant {
    pub id: String,
    pub client: String,
    /// The app's own name (Claude, ChatGPT).
    pub app: String,
    /// The name the user gave it (Claude, laptop).
    pub name: String,
    pub level: Level,
    /// `real`, or a test server's name.
    pub server: String,
    pub made: i64,
    pub until: i64,
    pub ended: Option<i64>,
}

impl Grant {
    pub fn live(&self, now: i64) -> bool {
        self.ended.is_none() && self.until > now
    }

    /// Where it may act, in words.
    pub fn server_words(&self) -> String {
        if self.server == "real" { "the real server".into() } else { self.server.clone() }
    }
}

fn grant_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Grant> {
    Ok(Grant {
        id: r.get(0)?,
        client: r.get(1)?,
        app: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
        name: r.get(2)?,
        level: Level::parse(&r.get::<_, String>(3)?).unwrap_or(Level::Read),
        server: r.get(4)?,
        made: r.get(5)?,
        until: r.get(6)?,
        ended: r.get(7)?,
    })
}

const GRANT: &str = "SELECT g.id, g.client, g.name, g.level, g.server, g.made, g.until, g.ended, 0, c.name
    FROM mcp_grants g LEFT JOIN mcp_clients c ON c.id = g.client";

/// A secret of the connector's own as kept: its hash, until when, the wrong tries, locked until when.
pub type Kept = (String, Option<i64>, i64, Option<i64>);

/// The connector's part of `moi.db`.
#[derive(Debug)]
pub struct Store<'a> {
    pub db: &'a Db,
}

impl<'a> Store<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    fn c(&self) -> &rusqlite::Connection {
        self.db.conn()
    }

    // ------------------------------------------------------------------ apps that signed up

    pub fn add_client(&self, id: &str, name: &str, redirects: &[String], at: i64) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_clients (id, name, redirect_uris, made) VALUES (?1, ?2, ?3, ?4)",
                params![id, name, serde_json::to_string(redirects).unwrap_or_default(), at],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn client(&self, id: &str) -> Result<Option<Client>, Error> {
        self.c()
            .query_row("SELECT id, name, redirect_uris FROM mcp_clients WHERE id = ?1", [id], |r| {
                Ok(Client {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    redirect_uris: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                })
            })
            .optional()
            .map_err(err)
    }

    pub fn clients(&self) -> Result<usize, Error> {
        self.c()
            .query_row("SELECT count(*) FROM mcp_clients", [], |r| r.get::<_, i64>(0))
            .map(|n| n as usize)
            .map_err(err)
    }

    // ------------------------------------------------------------------ grants

    #[allow(clippy::too_many_arguments)]
    pub fn add_grant(
        &self,
        id: &str,
        client: &str,
        name: &str,
        level: Level,
        server: &str,
        made: i64,
        until: i64,
    ) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_grants (id, client, name, level, server, made, until) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, client, name, level.name(), server, made, until],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn grant(&self, id: &str) -> Result<Option<Grant>, Error> {
        self.c().query_row(&format!("{GRANT} WHERE g.id = ?1"), [id], grant_row).optional().map_err(err)
    }

    /// Every grant that has not ended, newest first.
    pub fn grants(&self, now: i64) -> Result<Vec<Grant>, Error> {
        let mut st = self
            .c()
            .prepare(&format!("{GRANT} WHERE g.ended IS NULL AND g.until > ?1 ORDER BY g.made DESC"))
            .map_err(err)?;
        let rows = st.query_map([now], grant_row).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    /// End a grant: its tokens and windows end with it.
    pub fn end_grant(&self, id: &str, at: i64) -> Result<bool, Error> {
        let n = self
            .c()
            .execute("UPDATE mcp_grants SET ended = ?2 WHERE id = ?1 AND ended IS NULL", params![id, at])
            .map_err(err)?;
        self.c().execute("DELETE FROM mcp_tokens WHERE grant_id = ?1", [id]).map_err(err)?;
        self.c()
            .execute(
                "UPDATE mcp_windows SET closed = ?2, why_closed = 'the grant ended' WHERE grant_id = ?1 AND closed IS NULL",
                params![id, at],
            )
            .map_err(err)?;
        Ok(n > 0)
    }

    // ------------------------------------------------------------------ tokens and codes

    pub fn add_token(&self, token: &str, grant: &str, kind: &str, until: i64) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_tokens (hash, grant_id, kind, until) VALUES (?1, ?2, ?3, ?4)",
                params![hash(token), grant, kind, until],
            )
            .map(|_| ())
            .map_err(err)
    }

    /// The grant a token of `kind` is for, while both are live.
    pub fn token_grant(&self, token: &str, kind: &str, now: i64) -> Result<Option<Grant>, Error> {
        let id: Option<String> = self
            .c()
            .query_row(
                "SELECT grant_id FROM mcp_tokens WHERE hash = ?1 AND kind = ?2 AND until > ?3 AND used IS NULL",
                params![hash(token), kind, now],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        match id {
            Some(id) => Ok(self.grant(&id)?.filter(|g| g.live(now))),
            None => Ok(None),
        }
    }

    /// Use a refresh token once: `false` when it was used already (then the whole grant's tokens
    /// go, as OAuth 2.1 says for a refresh token replayed).
    pub fn use_refresh(&self, token: &str, now: i64) -> Result<bool, Error> {
        let n = self
            .c()
            .execute(
                "UPDATE mcp_tokens SET used = ?2 WHERE hash = ?1 AND kind = 'refresh' AND used IS NULL",
                params![hash(token), now],
            )
            .map_err(err)?;
        if n == 0 {
            let grant: Option<String> = self
                .c()
                .query_row("SELECT grant_id FROM mcp_tokens WHERE hash = ?1", [hash(token)], |r| r.get(0))
                .optional()
                .map_err(err)?;
            if let Some(grant) = grant {
                self.c().execute("DELETE FROM mcp_tokens WHERE grant_id = ?1", [grant]).map_err(err)?;
            }
        }
        Ok(n > 0)
    }

    pub fn add_code(
        &self,
        code: &str,
        client: &str,
        redirect: &str,
        challenge: &str,
        grant: &str,
        until: i64,
    ) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_codes (hash, client, redirect, challenge, grant_id, until) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![hash(code), client, redirect, challenge, grant, until],
            )
            .map(|_| ())
            .map_err(err)
    }

    /// Take an authorization code: (client, redirect, PKCE challenge, grant), once.
    pub fn take_code(&self, code: &str, now: i64) -> Result<Option<(String, String, String, String)>, Error> {
        let found = self
            .c()
            .query_row(
                "SELECT client, redirect, challenge, grant_id FROM mcp_codes WHERE hash = ?1 AND until > ?2",
                params![hash(code), now],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(err)?;
        self.c()
            .execute("DELETE FROM mcp_codes WHERE hash = ?1 OR until <= ?2", params![hash(code), now])
            .map_err(err)?;
        Ok(found)
    }

    // ------------------------------------------------------------------ plans

    pub fn add_plan(
        &self,
        id: &str,
        grant: &str,
        plan: &Value,
        tier: &str,
        made: i64,
        until: i64,
    ) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_plans (id, grant_id, words, answers, plan, digest, tier, made, until)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    grant,
                    plan["words"].to_string(),
                    plan["answers"].to_string(),
                    plan.to_string(),
                    plan["digest"].as_str().unwrap_or_default(),
                    tier,
                    made,
                    until
                ],
            )
            .map(|_| ())
            .map_err(err)
    }

    /// A plan: (its grant, the plan, until when).
    pub fn plan(&self, id: &str) -> Result<Option<(String, Value, i64)>, Error> {
        self.c()
            .query_row("SELECT grant_id, plan, until FROM mcp_plans WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or(Value::Null), r.get(2)?))
            })
            .optional()
            .map_err(err)
    }

    pub fn replace_plan(&self, id: &str, plan: &Value) -> Result<(), Error> {
        self.c()
            .execute(
                "UPDATE mcp_plans SET plan = ?2, digest = ?3 WHERE id = ?1",
                params![id, plan.to_string(), plan["digest"].as_str().unwrap_or_default()],
            )
            .map(|_| ())
            .map_err(err)
    }

    // ------------------------------------------------------------------ approvals

    pub fn add_approval(&self, a: &Approval) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_approvals (id, plan, grant_id, why, sent, made, until) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![a.id, a.plan, a.grant, a.why, serde_json::to_string(&a.sent).unwrap_or_default(), a.made, a.until],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn approval(&self, id: &str) -> Result<Option<Approval>, Error> {
        self.c().query_row(&format!("{APPROVAL} WHERE id = ?1"), [id], approval_row).optional().map_err(err)
    }

    /// The approvals nobody answered yet, that have not run out, oldest first.
    pub fn waiting(&self, now: i64) -> Result<Vec<Approval>, Error> {
        let mut st =
            self.c().prepare(&format!("{APPROVAL} WHERE answer IS NULL AND until > ?1 ORDER BY made")).map_err(err)?;
        let rows = st.query_map([now], approval_row).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    /// Answer an approval, once: `false` when it was answered already or ran out.
    pub fn answer(
        &self,
        id: &str,
        answer: &str,
        reason: Option<&str>,
        window: Option<i64>,
        at: i64,
    ) -> Result<bool, Error> {
        let n = self
            .c()
            .execute(
                "UPDATE mcp_approvals SET answer = ?2, reason = ?3, window = ?4, answered = ?5
                 WHERE id = ?1 AND answer IS NULL AND until > ?5",
                params![id, answer, reason, window, at],
            )
            .map_err(err)?;
        Ok(n > 0)
    }

    /// Put an approval back to waiting: its plan was made again, and the user answers the new one.
    pub fn reopen(&self, id: &str) -> Result<(), Error> {
        self.c()
            .execute(
                "UPDATE mcp_approvals SET answer = NULL, answered = NULL, window = NULL, reason = NULL WHERE id = ?1",
                [id],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn set_sent(&self, id: &str, sent: &[String]) -> Result<(), Error> {
        self.c()
            .execute(
                "UPDATE mcp_approvals SET sent = ?2 WHERE id = ?1",
                params![id, serde_json::to_string(sent).unwrap_or_default()],
            )
            .map(|_| ())
            .map_err(err)
    }

    /// Approvals that ran out unanswered are marked so, once: their ids.
    pub fn expire(&self, now: i64) -> Result<Vec<String>, Error> {
        let mut st =
            self.c().prepare("SELECT id FROM mcp_approvals WHERE answer IS NULL AND until <= ?1").map_err(err)?;
        let ids: Vec<String> =
            st.query_map([now], |r| r.get(0)).map_err(err)?.collect::<Result<_, _>>().map_err(err)?;
        self.c()
            .execute(
                "UPDATE mcp_approvals SET answer = 'expired', answered = until WHERE answer IS NULL AND until <= ?1",
                [now],
            )
            .map_err(err)?;
        Ok(ids)
    }

    /// The approvals answered or run out lately, newest first.
    pub fn answered(&self, limit: usize) -> Result<Vec<Approval>, Error> {
        let mut st = self
            .c()
            .prepare(&format!("{APPROVAL} WHERE answer IS NOT NULL ORDER BY answered DESC LIMIT ?1"))
            .map_err(err)?;
        let rows = st.query_map([limit as i64], approval_row).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    // ------------------------------------------------------------------ windows

    pub fn open_window(&self, id: &str, grant: &str, kind: &str, from: i64, until: i64) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_windows (id, grant_id, kind, opened, until) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, grant, kind, from, until],
            )
            .map(|_| ())
            .map_err(err)
    }

    /// The window of `kind` open now for a grant.
    pub fn window(&self, grant: &str, kind: &str, now: i64) -> Result<Option<Window>, Error> {
        self.c()
            .query_row(
                &format!(
                    "{WINDOW} WHERE grant_id = ?1 AND kind = ?2 AND closed IS NULL AND until > ?3 ORDER BY opened DESC"
                ),
                params![grant, kind, now],
                window_row,
            )
            .optional()
            .map_err(err)
    }

    pub fn window_by_id(&self, id: &str) -> Result<Option<Window>, Error> {
        self.c().query_row(&format!("{WINDOW} WHERE id = ?1"), [id], window_row).optional().map_err(err)
    }

    /// Every window open now.
    pub fn windows(&self, now: i64) -> Result<Vec<Window>, Error> {
        let mut st =
            self.c().prepare(&format!("{WINDOW} WHERE closed IS NULL AND until > ?1 ORDER BY opened")).map_err(err)?;
        let rows = st.query_map([now], window_row).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    /// The latest window of `grant`, open or ended.
    pub fn last_window(&self, grant: &str, kind: &str) -> Result<Option<Window>, Error> {
        self.c()
            .query_row(
                &format!(
                    "{WINDOW} WHERE grant_id = ?1 AND kind = ?2 ORDER BY closed IS NULL DESC, opened DESC LIMIT 1"
                ),
                [grant, kind],
                window_row,
            )
            .optional()
            .map_err(err)
    }

    /// Mark the push before `id` ends as sent; false when it was already.
    pub fn warn_window(&self, id: &str, at: i64) -> Result<bool, Error> {
        let n = self
            .c()
            .execute("UPDATE mcp_windows SET warned = ?2 WHERE id = ?1 AND warned IS NULL", params![id, at])
            .map_err(err)?;
        Ok(n == 1)
    }

    pub fn close_window(&self, id: &str, why: &str, at: i64) -> Result<bool, Error> {
        let n = self
            .c()
            .execute(
                "UPDATE mcp_windows SET closed = ?2, why_closed = ?3 WHERE id = ?1 AND closed IS NULL",
                params![id, at, why],
            )
            .map_err(err)?;
        Ok(n > 0)
    }

    pub fn extend_window(&self, id: &str, until: i64) -> Result<(), Error> {
        self.c().execute("UPDATE mcp_windows SET until = ?2 WHERE id = ?1", params![id, until]).map(|_| ()).map_err(err)
    }

    // ------------------------------------------------------------------ jobs

    pub fn add_job(&self, job: &Job) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_jobs (id, grant_id, kind, words, state, started, window) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![job.id, job.grant, job.kind, job.words, job.state, job.started, job.window],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn update_job(
        &self,
        id: &str,
        state: &str,
        output: &str,
        changes: &Value,
        exit: Option<i64>,
        ended: Option<i64>,
    ) -> Result<(), Error> {
        self.c()
            .execute(
                "UPDATE mcp_jobs SET state = ?2, output = ?3, changes = ?4, exit = ?5, ended = ?6 WHERE id = ?1",
                params![id, state, output, changes.to_string(), exit, ended],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn job(&self, id: &str) -> Result<Option<Job>, Error> {
        self.c().query_row(&format!("{JOB} WHERE id = ?1"), [id], job_row).optional().map_err(err)
    }

    /// The jobs of a window, or of a grant's kind, newest last.
    pub fn jobs_of_window(&self, window: &str) -> Result<Vec<Job>, Error> {
        let mut st = self.c().prepare(&format!("{JOB} WHERE window = ?1 ORDER BY started, rowid")).map_err(err)?;
        let rows = st.query_map([window], job_row).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    pub fn running(&self) -> Result<Vec<Job>, Error> {
        let mut st = self.c().prepare(&format!("{JOB} WHERE state = 'running' ORDER BY started")).map_err(err)?;
        let rows = st.query_map([], job_row).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    /// Jobs left running by a daemon that stopped: reported as stopped, with what they had done.
    pub fn stop_left_over(&self, at: i64) -> Result<usize, Error> {
        self.c().execute("UPDATE mcp_jobs SET state = 'stopped', ended = ?1 WHERE state = 'running'", [at]).map_err(err)
    }

    // ------------------------------------------------------------------ calls

    pub fn call(
        &self,
        at: i64,
        grant: &str,
        tool: &str,
        words: Option<&str>,
        outcome: &str,
        job: Option<&str>,
    ) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_calls (at, grant_id, tool, words, outcome, job) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![at, grant, tool, words, outcome, job],
            )
            .map_err(err)?;
        // kept 90 days
        self.c().execute("DELETE FROM mcp_calls WHERE at < ?1", [at - 90 * 86_400]).map(|_| ()).map_err(err)
    }

    /// The latest calls. One that applied something says what came of it: how many changes were made.
    pub fn calls(&self, limit: usize) -> Result<Vec<Call>, Error> {
        let mut st = self
            .c()
            .prepare(
                "SELECT c.at, c.grant_id, c.tool, c.words, c.outcome, c.job, g.name, j.state, j.changes FROM mcp_calls c
                 LEFT JOIN mcp_grants g ON g.id = c.grant_id LEFT JOIN mcp_jobs j ON j.id = c.job ORDER BY c.at DESC, c.id DESC LIMIT ?1",
            )
            .map_err(err)?;
        let rows = st
            .query_map([limit as i64], |r| {
                let outcome: String = r.get(4)?;
                let changes: Value =
                    r.get::<_, Option<String>>(8)?.and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_default();
                let came = match (r.get::<_, Option<String>>(7)?.as_deref(), changes.as_array().map_or(0, Vec::len)) {
                    (Some("done"), 1) => Some("1 change".to_string()),
                    (Some("done"), n) => Some(format!("{n} changes")),
                    (Some("running") | None, _) => None,
                    (Some(other), _) => Some(other.to_string()),
                };
                Ok(Call {
                    at: r.get(0)?,
                    grant: r.get(1)?,
                    tool: r.get(2)?,
                    words: r.get(3)?,
                    outcome: match (outcome.strip_prefix("applying"), came) {
                        (Some(note), Some(came)) => format!("{came}{note}"),
                        _ => outcome,
                    },
                    job: r.get(5)?,
                    who: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                })
            })
            .map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    // ------------------------------------------------------------------ passkeys, PIN, setup, sign-ins

    pub fn add_passkey(&self, c: &super::webauthn::Credential, name: &str, at: i64) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO passkeys (id, name, public_key, alg, sign_count, made) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![c.id, name, c.key, c.alg, c.sign_count, at],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn passkeys(&self) -> Result<Vec<Passkey>, Error> {
        let mut st = self
            .c()
            .prepare("SELECT id, name, public_key, alg, sign_count, made, used FROM passkeys ORDER BY made")
            .map_err(err)?;
        let rows = st
            .query_map([], |r| {
                Ok(Passkey {
                    credential: super::webauthn::Credential {
                        id: r.get(0)?,
                        key: r.get(2)?,
                        alg: r.get(3)?,
                        sign_count: r.get(4)?,
                    },
                    name: r.get(1)?,
                    made: r.get(5)?,
                    used: r.get(6)?,
                })
            })
            .map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    pub fn used_passkey(&self, id: &str, count: u32, at: i64) -> Result<(), Error> {
        self.c()
            .execute("UPDATE passkeys SET sign_count = ?2, used = ?3 WHERE id = ?1", params![id, count, at])
            .map(|_| ())
            .map_err(err)
    }

    pub fn remove_passkey(&self, id: &str) -> Result<bool, Error> {
        self.c().execute("DELETE FROM passkeys WHERE id = ?1", [id]).map(|n| n > 0).map_err(err)
    }

    /// A secret of the connector's own: (its hash, until, tries, locked until).
    pub fn secret(&self, name: &str) -> Result<Option<Kept>, Error> {
        self.c()
            .query_row("SELECT value, until, tries, locked_until FROM mcp_secrets WHERE name = ?1", [name], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()
            .map_err(err)
    }

    pub fn set_secret(&self, name: &str, value: &str, until: Option<i64>) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_secrets (name, value, until, tries) VALUES (?1, ?2, ?3, 0)
                 ON CONFLICT(name) DO UPDATE SET value = ?2, until = ?3, tries = 0, locked_until = NULL",
                params![name, value, until],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn remove_secret(&self, name: &str) -> Result<(), Error> {
        self.c().execute("DELETE FROM mcp_secrets WHERE name = ?1", [name]).map(|_| ()).map_err(err)
    }

    pub fn set_tries(&self, name: &str, tries: i64, locked_until: Option<i64>) -> Result<(), Error> {
        self.c()
            .execute(
                "UPDATE mcp_secrets SET tries = ?2, locked_until = ?3 WHERE name = ?1",
                params![name, tries, locked_until],
            )
            .map(|_| ())
            .map_err(err)
    }

    pub fn add_session(&self, cookie: &str, made: i64, until: i64) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_sessions (hash, made, until) VALUES (?1, ?2, ?3)",
                params![hash(cookie), made, until],
            )
            .map_err(err)?;
        self.c().execute("DELETE FROM mcp_sessions WHERE until <= ?1", [made]).map(|_| ()).map_err(err)
    }

    pub fn session(&self, cookie: &str, now: i64) -> Result<bool, Error> {
        self.c()
            .query_row("SELECT 1 FROM mcp_sessions WHERE hash = ?1 AND until > ?2", params![hash(cookie), now], |_| {
                Ok(())
            })
            .optional()
            .map(|r| r.is_some())
            .map_err(err)
    }

    pub fn end_sessions(&self) -> Result<(), Error> {
        self.c().execute("DELETE FROM mcp_sessions", []).map(|_| ()).map_err(err)
    }

    pub fn add_challenge(&self, challenge: &str, purpose: &str, until: i64) -> Result<(), Error> {
        self.c()
            .execute(
                "INSERT INTO mcp_challenges (hash, purpose, until) VALUES (?1, ?2, ?3)",
                params![hash(challenge), purpose, until],
            )
            .map(|_| ())
            .map_err(err)
    }

    /// Take a challenge, once: its purpose, while it has not run out.
    pub fn take_challenge(&self, challenge: &str, now: i64) -> Result<Option<String>, Error> {
        let purpose = self
            .c()
            .query_row(
                "SELECT purpose FROM mcp_challenges WHERE hash = ?1 AND until > ?2",
                params![hash(challenge), now],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        self.c()
            .execute("DELETE FROM mcp_challenges WHERE hash = ?1 OR until <= ?2", params![hash(challenge), now])
            .map_err(err)?;
        Ok(purpose)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Approval {
    pub id: String,
    pub plan: String,
    pub grant: String,
    pub why: String,
    pub sent: Vec<String>,
    pub made: i64,
    pub until: i64,
    pub answer: Option<String>,
    pub reason: Option<String>,
    pub answered: Option<i64>,
    pub window: Option<i64>,
}

const APPROVAL: &str =
    "SELECT id, plan, grant_id, why, sent, made, until, answer, reason, answered, window FROM mcp_approvals";

fn approval_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Approval> {
    Ok(Approval {
        id: r.get(0)?,
        plan: r.get(1)?,
        grant: r.get(2)?,
        why: r.get(3)?,
        sent: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
        made: r.get(5)?,
        until: r.get(6)?,
        answer: r.get(7)?,
        reason: r.get(8)?,
        answered: r.get(9)?,
        window: r.get(10)?,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Window {
    pub id: String,
    pub grant: String,
    /// `writes` or `root`.
    pub kind: String,
    pub opened: i64,
    pub until: i64,
    pub closed: Option<i64>,
    pub why_closed: Option<String>,
}

const WINDOW: &str = "SELECT id, grant_id, kind, opened, until, closed, why_closed FROM mcp_windows";

fn window_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Window> {
    Ok(Window {
        id: r.get(0)?,
        grant: r.get(1)?,
        kind: r.get(2)?,
        opened: r.get(3)?,
        until: r.get(4)?,
        closed: r.get(5)?,
        why_closed: r.get(6)?,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub id: String,
    pub grant: String,
    /// `apply` or `exec`.
    pub kind: String,
    /// The command line, or the plan's id and command line.
    pub words: String,
    /// `running`, `done`, `failed`, `stopped`.
    pub state: String,
    pub output: String,
    pub changes: Value,
    pub exit: Option<i64>,
    pub started: i64,
    pub ended: Option<i64>,
    pub window: Option<String>,
}

const JOB: &str =
    "SELECT id, grant_id, kind, words, state, output, changes, exit, started, ended, window FROM mcp_jobs";

fn job_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Job> {
    Ok(Job {
        id: r.get(0)?,
        grant: r.get(1)?,
        kind: r.get(2)?,
        words: r.get(3)?,
        state: r.get(4)?,
        output: r.get(5)?,
        changes: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or(Value::Null),
        exit: r.get(7)?,
        started: r.get(8)?,
        ended: r.get(9)?,
        window: r.get(10)?,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Call {
    pub at: i64,
    pub grant: String,
    pub who: String,
    pub tool: String,
    pub words: Option<String>,
    pub outcome: String,
    pub job: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Passkey {
    pub credential: super::webauthn::Credential,
    pub name: String,
    pub made: i64,
    pub used: Option<i64>,
}
