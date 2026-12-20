//! A word that must be typed before something that cannot be undone (ARCHITECTURE.md § How moi
//! talks, "What must be typed").
//!
//! The question shows the word in quotes, so that it is told apart from the words around it. Enter,
//! no answer and no terminal keep everything. Anything else that is not the word is not taken for a
//! no: the question is asked once more, saying what was typed and what was asked for.

use crate::host::Host;
use crate::talk::{self, Question};

/// Ask through `ask` for `word`: true only when it was typed, at the first or the second asking.
pub fn asked(question: &Question, word: &str, mut ask: impl FnMut(&Question) -> Option<String>) -> bool {
    let typed = match ask(question).as_deref().map(str::trim) {
        Some(answer) if answer == word => return true,
        Some(answer) if !answer.is_empty() => answer.to_string(),
        _ => return false,
    };
    ask(&again(question, &typed, word)).is_some_and(|answer| answer.trim() == word)
}

/// The question asked once more, after `typed` was answered where `word` was asked for.
pub fn again(question: &Question, typed: &str, word: &str) -> Question {
    let mut again = question.clone();
    again.now = Some(format!(
        "you typed \"{typed}\", which is not what goes on: only \"{word}\", typed as it stands, does, and Enter keeps everything as it is. {}",
        question.now.clone().unwrap_or_default()
    ));
    again
}

/// Ask at the terminal for `word`.
pub fn word(host: &dyn Host, question: &Question, word: &str) -> bool {
    asked(question, word, |question| talk::ask_line(host, question))
}
