//! A Watchtower that kept containers up to date before moi did: its list is offered to moi once, and
//! once moi watches all of it, whether Watchtower goes (ARCHITECTURE.md § Updates (Watchtower)).

use std::path::Path;

use serde_json::Value;

use super::apply::{Compose, name_of, ran, running};
use super::{Kept, One, compose, watch};
use crate::docker::{Docker, labels};
use crate::host::Cmd;
use crate::routes::Cx;
use crate::talk::{self, Change, Place, Question};
use crate::undo::{self, Action};

const LABEL: &str = "com.centurylinklabs.watchtower.enable";
const LIST: &str = "list";
const REMOVE: &str = "remove";

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// The Watchtower that runs here.
fn running_one(ones: &[One]) -> Option<&One> {
    ones.iter().find(|one| {
        let image = one.image.split('@').next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
        image.split(':').next() == Some("watchtower") && running(&one.c)
    })
}

/// What it updates: the containers named on its command line, or those with its label where it asks
/// for one, or every one that does not refuse. Without what moi leaves to somebody else.
fn updates<'a>(tower: &One, ones: &'a [One]) -> Vec<&'a One> {
    let words = |v: &Value| -> Vec<String> {
        v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
    };
    let command = words(&tower.c["Config"]["Cmd"]);
    let env = words(&tower.c["Config"]["Env"]);
    let by_label = command.iter().any(|w| w == "--label-enable" || w == "--label-enable=true")
        || env.iter().any(|line| line.eq_ignore_ascii_case("WATCHTOWER_LABEL_ENABLE=true"));
    let named: Vec<&str> =
        command.iter().map(String::as_str).filter(|w| ones.iter().any(|one| one.container == **w)).collect();
    ones.iter()
        .filter(|one| one.container != tower.container && one.not.is_none())
        .filter(|one| {
            let label = text(&labels(&one.c)[LABEL]).to_ascii_lowercase();
            if !named.is_empty() {
                named.contains(&one.container.as_str())
            } else if by_label {
                label == "true"
            } else {
                label != "false"
            }
        })
        .collect()
}

/// What there is to say about it without asking: a line for `moi updates`.
pub fn line(ones: &[One], kept: &Kept) -> Option<String> {
    let tower = running_one(ones)?;
    let its = updates(tower, ones);
    let left = its.iter().filter(|one| !one.watched).count();
    if left > 0 && !kept.watchtower.contains_key(LIST) {
        Some(format!(
            "Watchtower updates {} of these: `moi doctor` at a terminal asks whether moi does it instead.",
            its.len()
        ))
    } else if left == 0 && !kept.watchtower.contains_key(REMOVE) {
        Some(
            "moi watches everything Watchtower updates: `moi doctor` at a terminal asks whether Watchtower goes."
                .to_string(),
        )
    } else {
        None
    }
}

fn answer(cx: &Cx<'_>, what: &str, yes: bool) {
    let mut kept = Kept::load(cx.db);
    kept.watchtower.insert(what.to_string(), yes);
    kept.save(cx.db);
}

/// Ask, at a terminal, what waits to be asked: once whether moi takes its list over, and once all of
/// it is moi's, whether Watchtower goes. Returns what was done, in lines.
pub fn settle(cx: &Cx<'_>, docker: &Docker) -> Vec<String> {
    let mut lines = Vec::new();
    if !cx.host.at_terminal() {
        return lines;
    }
    let Ok(mut ones) = super::list(cx.host, docker, &cx.loaded.config) else { return lines };
    let Some(tower) = running_one(&ones).cloned() else { return lines };
    let keys: Vec<String> = updates(&tower, &ones).iter().map(|one| one.key.clone()).collect();
    let kept = Kept::load(cx.db);
    let left: Vec<One> = ones.iter().filter(|one| keys.contains(&one.key) && !one.watched).cloned().collect();
    if !left.is_empty() && !kept.watchtower.contains_key(LIST) {
        let names = left.iter().map(|one| one.container.as_str()).collect::<Vec<_>>().join(", ");
        let question = Question::yes_no(
            "The containers Watchtower keeps up to date",
            "Let moi do it instead?",
            "Watchtower goes on as it does now; moi does not ask again (`moi updates watch` puts one on moi's list).",
        )
        .now(format!("Watchtower (the container {}) updates {names}.", tower.container))
        .yes("moi updates them each night after the backup: it copies what an app keeps first, waits until the app is well on its new image, and puts everything back if it is not. A new major version is asked about.")
        .undo(format!("`moi updates unwatch {}` takes them off again.", names.replace(", ", " ")));
        match talk::ask_yes_no(cx.host.as_ref(), &question, true) {
            Some(true) => {
                for one in &left {
                    match watch(cx, one, true, "you said yes to moi doing what Watchtower did") {
                        Ok(_) => {
                            if let Some(one) = ones.iter_mut().find(|o| o.key == one.key) {
                                one.watched = true;
                            }
                        }
                        Err(why) => lines.push(format!("{} is not watched yet: {why}", one.app)),
                    }
                }
                answer(cx, LIST, true);
            }
            Some(false) => answer(cx, LIST, false),
            None => return lines,
        }
    }
    let all = ones.iter().filter(|one| keys.contains(&one.key)).all(|one| one.watched);
    if all && !Kept::load(cx.db).watchtower.contains_key(REMOVE) {
        let compose = Compose::of(cx.host.as_ref(), &tower.c);
        let question = Question::yes_no(
            format!("Watchtower, the container {}", tower.container),
            "Remove it?",
            "it stays, and both update the same containers: Watchtower without a copy or a look at whether the app is well.",
        )
        .now("moi keeps everything up to date that Watchtower does.")
        .yes(match &compose {
            Some(compose) => format!(
                "moi removes its container and takes it out of {}, whose copy from before goes into moi's archive.",
                compose.files.join(", ")
            ),
            None => "moi removes its container; its description goes into moi's archive.".to_string(),
        })
        .undo(undo::LISTED);
        match talk::ask_yes_no(cx.host.as_ref(), &question, true) {
            Some(true) => match remove(cx, docker, &tower, compose.as_ref()) {
                Ok(()) => {}
                Err(why) => lines.push(format!("Watchtower was not removed: {why}")),
            },
            Some(false) => answer(cx, REMOVE, false),
            None => {}
        }
    }
    lines
}

fn remove(cx: &Cx<'_>, docker: &Docker, tower: &One, compose: Option<&Compose>) -> Result<(), String> {
    let host = cx.host.as_ref();
    let (after, action) = match compose {
        Some(compose) => {
            let mut why = String::new();
            let mut found = None;
            for path in &compose.files {
                let text = host.read_to_string(Path::new(path)).unwrap_or_default();
                match compose::without(&text, &compose.service) {
                    Ok(new) => found = Some((path.clone(), new)),
                    Err(e) => why = format!("{path}: {e}"),
                }
            }
            let (path, new) = found.ok_or(why)?;
            let file = undo::copied(host, &cx.state.archive(), Path::new(&path));
            let mode = host.metadata(Path::new(&path)).map(|m| m.mode & 0o7777).unwrap_or(0o644);
            host.write(Path::new(&path), new.as_bytes(), mode).map_err(|e| format!("cannot write {path}: {e}"))?;
            (
                format!("gone, and no longer in {path}"),
                Action::all(vec![file, Action::Compose { dir: compose.dir.clone() }]),
            )
        }
        None => {
            let now = crate::host::unix_seconds(host.now());
            let kept = cx.state.archive().join("updates").join(format!("{}-watchtower", crate::archive::stamp_at(now)));
            host.create_dir_all(&kept, 0o700).map_err(|e| format!("cannot create {}: {e}", kept.display()))?;
            let file = kept.join("container.json");
            let described = serde_json::to_string_pretty(&tower.c).unwrap_or_default();
            host.write(&file, described.as_bytes(), 0o600)
                .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
            ("gone".to_string(), Action::Remade { name: name_of(&tower.c), described: file.display().to_string() })
        }
    };
    let _ = docker.stop(&tower.container);
    ran(host, Cmd::new("docker").args(["rm", "-f", tower.container.as_str()]))?;
    talk::changed(
        host,
        Change::new(
            Place::Server,
            format!("Watchtower (the container {})", tower.container),
            "you said yes to removing it: moi keeps up to date what it did",
        )
        .before("running, and updating the same containers")
        .after(after)
        .undo(undo::command(action)),
    );
    Ok(())
}

/// Make a container again from its description (`moi undo`).
///
/// # Errors
/// What stopped it, in words.
pub fn remade(cx: &Cx<'_>, docker: &Docker, name: &str, described: &str) -> Result<(), String> {
    let text = cx.host.read_to_string(Path::new(described)).map_err(|e| format!("cannot read {described}: {e}"))?;
    let c: Value = serde_json::from_str(&text).map_err(|e| format!("{described} does not read: {e}"))?;
    let image = self::text(&c["Config"]["Image"]);
    ran(
        cx.host.as_ref(),
        Cmd::new("docker").args(["pull", "--quiet", image]).timeout(std::time::Duration::from_secs(1800)),
    )?;
    let old = docker.image(self::text(&c["Image"])).unwrap_or(Value::Null);
    docker
        .create_container(name, &super::apply::spec_of(&c, &old, image))
        .and_then(|_| docker.start(name))
        .map_err(|e| e.to_string())
}
