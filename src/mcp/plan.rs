//! A plan: what a command line would change, made by running it on a host that changes nothing, and
//! the apply of exactly that plan.
//!
//! Spec: ARCHITECTURE.md § The connector (Plans).
//!
//! A plan holds the changes the command announced (what, before → after, why, its undo), what it
//! would have done underneath (files, programs, requests), each question it asked with its id, choices
//! and default, its output, and a digest of all of that. The apply makes the plan again first: a
//! different digest means the server changed, and the new plan is given instead of applying the old.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use clap::Parser;
use serde::{Deserialize, Serialize};
use sha2::Digest;

use super::tiers::{self, Tier, Why};
use crate::host::Host;
use crate::host::answering::AnsweringHost;
use crate::host::dry::{Asked, DryHost, Effect};
use crate::talk::Change;

/// What a command line would do.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    /// The command line, without `moi`.
    pub words: Vec<String>,
    /// `read`, `write` or `waits`.
    pub tier: String,
    /// Why it waits for the user, in words; `None` when it does not.
    pub waits: Option<String>,
    /// The key of why it waits (`removal`, `root`, …), for the rules of write windows.
    pub why: Option<String>,
    /// Whether a write window lets it through.
    pub window_lets_through: bool,
    /// The changes the command announced, as `moi log` will show them.
    pub changes: Vec<Change>,
    /// What it would have done underneath.
    pub effects: Vec<Effect>,
    /// Every question it asked, in order.
    pub asked: Vec<Asked>,
    /// The answers given, by question id.
    pub answers: BTreeMap<String, String>,
    /// Secrets it asks for, typed on the approval page: their questions' ids.
    pub secrets: Vec<String>,
    /// What it printed.
    pub output: String,
    /// Its error, if it ended with one.
    pub error: Option<String>,
    /// Where the plan stops short: a request it did not send, whose answer what follows depends on.
    /// The changes and effects are those before it; the output is all the command said.
    pub partial: Option<String>,
    /// When it was made, in seconds: made again for its apply, it is made as at that time.
    #[serde(default)]
    pub clock: u64,
    pub digest: String,
}

/// The line in a partial plan's output after which what it says stands on made-up answers.
pub const MADE_UP: &str = "\n--- from here on, the plan ran on answers it made up ---\n";

/// What a command prints, kept where the host can see how far it got.
struct Shared(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Shared {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A command line turned into the arguments clap parses.
fn parse(words: &[String]) -> Result<crate::cli::Cli, String> {
    let argv = std::iter::once("moi".to_string()).chain(words.iter().cloned());
    crate::cli::Cli::try_parse_from(argv).map_err(|e| {
        let text = e.render().to_string();
        // what is wrong, with the arguments it names on lines of their own; the usage after it is left out
        let said: Vec<&str> = text.lines().map(str::trim).take_while(|l| !l.is_empty()).collect();
        if said.is_empty() {
            "not a moi command line".into()
        } else {
            said.join(" ").trim_start_matches("error: ").into()
        }
    })
}

/// Why a question a plan asks makes it wait: `--yes` answers moi's own questions, so what is still asked
/// is the user's to answer, with whatever answer the plan took, given or Enter's: a no can be kept as the
/// user's too. An answer whose question says that it cannot be undone, and a word typed before such a
/// thing (`crate::typed`: its question names it), is data gone for good. A secret is not one: it is typed
/// on the approval page.
#[must_use]
pub fn answered(q: &Asked) -> Option<Why> {
    if q.kind == "secret" {
        return None;
    }
    let answer = q.answer.as_deref().unwrap_or_default();
    let consents = match q.kind.as_str() {
        "yes_no" => answer != "no",
        _ => q.given && q.default.as_deref() != Some(answer),
    };
    let gone = q.text.lines().any(|l| l.trim().strip_prefix("Undo:").is_some_and(|u| u.trim().starts_with("none")));
    let prompt = q.text.lines().last().unwrap_or_default().trim();
    let typed = q.kind == "line"
        && q.given
        && (q.text.contains(&format!("\"{answer}\"")) || (prompt.starts_with("Type ") && prompt.contains(answer)));
    Some(if typed || (consents && gone) { Why::Data } else { Why::Answer })
}

/// Make the plan of `words` (the command line without `moi`) on `host`, which is only read.
///
/// # Errors
/// When the command line is not offered to a session, or is not one clap takes.
pub fn make(host: &Arc<dyn Host>, words: &[String], answers: &BTreeMap<String, String>) -> Result<Plan, String> {
    let now = host.now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    make_at(host, words, answers, now)
}

fn make_at(
    host: &Arc<dyn Host>,
    words: &[String],
    answers: &BTreeMap<String, String>,
    clock: u64,
) -> Result<Plan, String> {
    let (_, tier) = tiers::classify(words)?;
    let cli = parse(words)?;
    let printed = Arc::new(Mutex::new(Vec::new()));
    let dry = Arc::new(
        DryHost::new(Arc::clone(host), answers.clone())
            .printing_into(Arc::clone(&printed))
            .at(UNIX_EPOCH + Duration::from_secs(clock)),
    );
    let as_host: Arc<dyn Host> = Arc::clone(&dry) as Arc<dyn Host>;
    let mut out = Shared(Arc::clone(&printed));
    let (result, changes) = crate::cli::execute_by(&cli, as_host, &mut out, &cli.command.label());
    let mut out = printed.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let mut done = dry.done();
    let mut changes = changes;
    // it ran to its end and says what it found: nothing stopped it
    let found = matches!(result, Err(crate::error::Error::ProblemsFound));
    let mut error = result.err().map(|e| e.to_string());
    let mut partial = None;
    if let (Some(why), Some((before, effects, to))) = (&error, done.first_send.clone()) {
        // what came after a request that was not sent stands on an answer the plan made up
        changes.truncate(before);
        // but what it takes away after it is said and held to, as far as the plan can see it
        let after = done.effects.split_off((effects + 1).min(done.effects.len()));
        let own = made(done.effects.iter().chain(&after));
        let gone: Vec<String> = after
            .iter()
            .filter_map(|e| if let Effect::Remove { path } = e { Some(path.clone()) } else { None })
            .filter(|path| !own.contains(path.as_str()))
            .collect();
        if done.printed < out.len() {
            let rest = out.split_off(done.printed);
            out.extend_from_slice(MADE_UP.as_bytes());
            out.extend_from_slice(&rest);
        }
        partial = Some(format!(
            "The plan goes as far as {to}: what comes after depends on its answer. (Run on with a made-up answer, it stopped: {})",
            why.lines().next().unwrap_or(why)
        ));
        if let (Some(said), false) = (&mut partial, gone.is_empty()) {
            said.push_str(&format!(" After that it also removes {}.", gone.join(", ")));
        }
        done.effects.extend(gone.into_iter().map(|path| Effect::Remove { path }));
        error = None;
    }
    let mut why = match tier {
        Tier::Waits(w) => Some(w),
        _ => None,
    };
    if let Some(answer) = done.asked.iter().filter_map(answered).max_by_key(|w| !w.window_lets_through())
        && why.is_none_or(|w| w.window_lets_through() && !answer.window_lets_through())
    {
        why = Some(answer);
    }
    let secrets: Vec<String> = done.asked.iter().filter(|q| q.kind == "secret").map(|q| q.id.clone()).collect();
    // a command stops where its secret is not typed: the rest of it runs when the user types it
    if !secrets.is_empty() && error.is_some() && partial.is_none() {
        partial = Some("The plan goes as far as the secret it asks for: you type it on your approval page, and the command goes on from there.".to_string());
        error = None;
    }
    // it does its work and ends with a problem it names, as at the terminal: a backup whose copy cannot leave
    // the server is still made here
    if found && partial.is_none() && !changes.is_empty() {
        partial = Some("It ends with problems found: its output says which.".to_string());
        error = None;
    }
    // one that looks whether its change took finds none of it: a plan makes nothing
    if let Some(it) = error.as_ref().filter(|_| !found && partial.is_none() && !done.effects.is_empty()) {
        partial = Some(format!(
            "The plan stops after what is listed here, which a plan does not make: what comes after may depend on it. (It stopped: {})",
            it.lines().next().unwrap_or(it)
        ));
        error = None;
    }
    if !secrets.is_empty() && why.is_none_or(Why::window_lets_through) {
        why = Some(Why::Secret);
    }
    let tier_word = match (tier, why) {
        (_, Some(_)) => "waits",
        (Tier::Read, None) if changes.is_empty() => "read",
        _ => "write",
    };
    let mut plan = Plan {
        words: words.to_vec(),
        tier: tier_word.to_string(),
        waits: why.map(|w| w.because().to_string()),
        why: why.map(|w| w.key().to_string()),
        window_lets_through: why.is_none_or(Why::window_lets_through),
        changes: changes
            .into_iter()
            .map(|mut c| {
                c.by.clear();
                c
            })
            .collect(),
        effects: done.effects,
        // only what was asked here is answered when it is applied, and as it was taken here
        answers: done
            .asked
            .iter()
            .filter(|q| q.given)
            .filter_map(|q| Some((q.id.clone(), q.answer.clone()?)))
            .collect(),
        asked: done.asked,
        secrets,
        output: String::from_utf8_lossy(&out).to_string(),
        error,
        partial,
        clock,
        digest: String::new(),
    };
    plan.digest = digest(&plan, &kept_on(host.as_ref(), &cli));
    Ok(plan)
}

/// The digest of what a plan would do: the same when it is made again on a server that has not
/// changed, different when anything it would change is not as it was. What moi writes down for itself
/// in its state directory (`state`: what it saw of the server, which moves all the time) does not count: it
/// takes nothing from anybody. The order does not count either: a snapshot's parts run side by side. How large something new
/// comes out does not count either; how much is taken away does.
fn digest(plan: &Plan, kept: &[String]) -> String {
    let mut effects: Vec<String> = plan
        .effects
        .iter()
        .filter(|e| !own(e, kept))
        .map(|e| match e {
            Effect::Write { path, before: None, after } => {
                format!("makes {path}: {}", amounts_aside(after.as_deref().unwrap_or_default()))
            }
            other => serde_json::to_string(other).unwrap_or_default(),
        })
        .collect();
    effects.sort_unstable();
    let mut hash = sha2::Sha256::new();
    let part = serde_json::json!({
        "words": plan.words,
        "changes": plan.changes.iter().map(|c| {
            // of what is made anew: a backup is larger a second later, and is the same backup
            let after = match (&c.before, &c.after) {
                (Some(before), Some(after)) if before.starts_with("none") => Some(amounts_aside(after)),
                (_, after) => after.clone(),
            };
            (c.place.key(), &c.what, &c.before, after)
        }).collect::<Vec<_>>(),
        "effects": effects,
        "asked": plan.asked.iter().map(|q| (&q.id, &q.answer)).collect::<Vec<_>>(),
        "error": plan.error,
        "partial": plan.partial,
    });
    hash.update(part.to_string().as_bytes());
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A text without the amounts in it: "1091 files, 2.6 MB" is "# files, # MB".
fn amounts_aside(text: &str) -> String {
    const OF: [&str; 11] = ["files", "bytes", "B", "KB", "MB", "GB", "TB", "KiB", "MiB", "GiB", "TiB"];
    let words: Vec<&str> = text.split(' ').collect();
    let counts = |i: usize| {
        let number = words[i].trim_start_matches('(');
        let unit = words.get(i + 1).map_or("", |next| next.trim_end_matches([',', ')', '.', ';']));
        number.starts_with(|c: char| c.is_ascii_digit())
            && number.chars().all(|c| c.is_ascii_digit() || ".,".contains(c))
            && OF.contains(&unit)
    };
    (0..words.len()).map(|i| if counts(i) { "#" } else { words[i] }).collect::<Vec<_>>().join(" ")
}

/// Whether this only writes where moi keeps what is its own.
pub fn own(e: &Effect, kept: &[String]) -> bool {
    matches!(e, Effect::Write { path, .. } | Effect::Dir { path }
        if kept.iter().any(|dir| Path::new(path).starts_with(dir)))
}

/// Where moi keeps what is its own: its state directory, what its screen reads, and the backups here, one
/// directory for each minute.
pub fn kept_in(config: &crate::config::Config) -> Vec<String> {
    [Some(config.state.dir.clone()), Some("/run/moi".to_string()), config.backup.local_dir.clone()]
        .into_iter()
        .flatten()
        .collect()
}

/// [`kept_in`], of the server a plan is made on; without a configuration that reads, where it is by itself.
fn kept_on(host: &dyn Host, cli: &crate::cli::Cli) -> Vec<String> {
    match crate::config::load(host, &cli.paths()) {
        Ok(loaded) => kept_in(&loaded.config),
        Err(_) => vec!["/var/lib/moi".to_string(), "/run/moi".to_string()],
    }
}

/// The files and directories a plan made where nothing was: one it takes away again is no loss, and can
/// be named by the time.
fn made<'a>(effects: impl Iterator<Item = &'a Effect>) -> BTreeSet<&'a str> {
    effects
        .filter_map(|e| match e {
            Effect::Write { path, before: None, .. } | Effect::Dir { path } => Some(path.as_str()),
            _ => None,
        })
        .collect()
}

/// What of a plan must not have moved with the time alone, when the plan is made at two times: every
/// change, program, request and file, their numbers aside (a name or a text can hold the time), and what
/// is deleted by its whole path. What moi writes where it keeps its own (`kept`: a copy of the
/// firewall's rules, a backup) is left out: it takes nothing from anybody. What a command picks by its
/// age ("older than 12 hours") is more of these an hour later.
fn shape(plan: &Plan, kept: &[String]) -> Vec<String> {
    let numbers_aside = |text: &str| {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            match c.is_ascii_digit() {
                true if out.ends_with('#') => {}
                true => out.push('#'),
                false => out.push(c),
            }
        }
        out
    };
    let made = made(plan.effects.iter());
    let effects = plan.effects.iter().filter(|e| !own(e, kept)).map(|e| match e {
        Effect::Remove { path } if !made.contains(path.as_str()) => format!("removes {path}"),
        Effect::Write { path, .. } => numbers_aside(&format!("writes {path}")),
        other => numbers_aside(&serde_json::to_string(other).unwrap_or_default()),
    });
    let changes = plan
        .changes
        .iter()
        .map(|c| numbers_aside(&format!("{} {} {:?} {:?}", c.place.key(), c.what, c.before, c.after)));
    let asked = plan.asked.iter().map(|q| format!("asks {} {:?}", q.id, q.answer));
    let stops = [&plan.error, &plan.partial].map(|s| numbers_aside(s.as_deref().unwrap_or_default()));
    let mut all: Vec<String> = effects.chain(changes).chain(asked).chain(stops).collect();
    all.sort_unstable();
    all
}

/// How an apply ended.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Applied {
    /// It ran: its changes, each with its undo, and its output.
    Done { changes: Vec<Change>, output: String, error: Option<String>, unanswered: Vec<String> },
    /// The server changed since the plan: nothing was applied; here is the plan now.
    Changed { plan: Box<Plan> },
}

/// Apply `plan` on `host` as `by` (the session's name, for `moi log`), with `secrets` typed on the
/// approval page. The plan is made again first, and only applied if it is still the same.
///
/// # Errors
/// When the command line is no longer one moi takes.
pub fn apply(
    host: &Arc<dyn Host>,
    plan: &Plan,
    secrets: &BTreeMap<String, String>,
    by: &str,
    progress: Option<crate::host::answering::Progress>,
) -> Result<Applied, String> {
    // as at its own time it is the same plan, and the time that passed adds nothing to it
    let again = make_at(host, &plan.words, &plan.answers, plan.clock)?;
    let now = make(host, &plan.words, &plan.answers)?;
    let cli = parse(&plan.words)?;
    let kept = kept_on(host.as_ref(), &cli);
    if again.digest != plan.digest || shape(&now, &kept) != shape(plan, &kept) {
        return Ok(Applied::Changed { plan: Box::new(now) });
    }
    // each question is answered as in the plan: a given answer, or Enter for its default
    let answers: BTreeMap<String, String> = plan
        .asked
        .iter()
        .filter(|q| q.kind != "secret")
        .map(|q| (q.id.clone(), if q.given { q.answer.clone().unwrap_or_default() } else { String::new() }))
        .collect();
    let mut answering = AnsweringHost::new(Arc::clone(host), answers, secrets.clone());
    if let Some(progress) = progress {
        answering = answering.with_progress(progress);
    }
    let answering = Arc::new(answering);
    let mut out = Vec::new();
    let label = format!("{by}: {}", cli.command.label());
    let (result, changes) = crate::cli::execute_by(&cli, Arc::clone(&answering) as Arc<dyn Host>, &mut out, &label);
    Ok(Applied::Done {
        changes,
        output: String::from_utf8_lossy(&out).to_string(),
        error: result.err().map(|e| e.to_string()),
        unanswered: answering.unanswered(),
    })
}
