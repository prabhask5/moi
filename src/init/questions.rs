//! How `moi init` asks (ARCHITECTURE.md § Init, Questions): devbox's helpers
//! (`devbox_core::ask`) on `Host::ask`, so every question in moi and devbox reads the same.

use std::time::Duration;

pub use devbox_core::ask::{Answer, Question, agreed, choose};

use crate::host::Host;

/// How long a question waits for its answer.
const WAIT: Duration = Duration::from_secs(600);

/// Whoever is at the terminal, if anyone.
#[derive(Clone, Copy)]
pub struct Person<'h> {
    pub host: &'h dyn Host,
    /// `--yes`: every setup question gets Enter. Never an approval.
    pub yes: bool,
}

impl std::fmt::Debug for Person<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Person").field("yes", &self.yes).finish_non_exhaustive()
    }
}

impl Person<'_> {
    fn put(&self, question: &str, secret: bool) -> Option<String> {
        let answer = if secret { self.host.ask_secret(question, WAIT) } else { self.host.ask(question, WAIT) };
        answer.ok().flatten()
    }

    /// A setup question: `--yes` takes what is proposed.
    pub fn setup(&self) -> impl Fn(&str, bool) -> Option<String> + '_ {
        move |question, secret| if self.yes { Some(String::new()) } else { self.put(question, secret) }
    }

    /// An approval: only a person at the terminal gives one.
    pub fn approval(&self) -> impl Fn(&str, bool) -> Option<String> + '_ {
        move |question, secret| self.put(question, secret)
    }

    /// Ask one setup question; `trial` tries the answer at once.
    pub fn ask(&self, question: &Question<'_>, trial: &mut dyn FnMut(&str) -> Result<String, String>) -> Answer {
        question.ask(&self.setup(), trial)
    }

    /// Ask for text that needs no trial.
    pub fn text(&self, question: &Question<'_>) -> Answer {
        self.ask(question, &mut |value| Ok(value.to_string()))
    }

    /// `y` to a setup question; `--yes` says yes where yes is what moi proposes.
    pub fn yes_to(&self, question: &str, proposed: bool) -> bool {
        if self.yes {
            return proposed;
        }
        match self.put(question, false).as_deref().map(str::trim) {
            Some("") => proposed,
            Some(answer) => matches!(answer, "y" | "Y" | "yes"),
            // nobody there: what moi proposes, as for every other setup question
            None => proposed,
        }
    }
}
