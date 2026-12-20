//! Whether a job that is nobody's can still do its work: what it names that is gone, and how often
//! it is due (ARCHITECTURE.md § Cleanup (What can no longer work)). Where this cannot tell, the job works.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use crate::backup::under;
use crate::host::Host;

const DAY: i64 = 86_400;
/// Where systemd keeps the units of packages and of the machine.
const UNIT_DIRS: [&str; 5] = [
    "/etc/systemd/system",
    "/run/systemd/system",
    "/usr/lib/systemd/system",
    "/lib/systemd/system",
    "/usr/local/lib/systemd/system",
];
/// A path below these comes and goes by itself: that it is not there says nothing.
const COME_AND_GO: [&str; 9] =
    ["/tmp", "/var/tmp", "/run", "/var/run", "/dev", "/proc", "/sys", "/var/log", "/var/cache"];

/// The absolute paths a text names.
pub(super) fn paths_in(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(|line| line.split(|c: char| c.is_whitespace() || "\"';|&()<>=,`".contains(c)))
        .map(|word| word.trim_start_matches(['-', '+', '@', '!', ':']))
        .filter(|word| word.starts_with('/') && word.len() > 1)
        .map(|word| word.trim_end_matches('/').to_string())
        .collect()
}

/// How often a job is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Every {
    Seconds(i64),
    /// When something happens (the machine starts, a path changes): no time says it is late.
    Event,
    /// It has a schedule this cannot read.
    Unknown,
}

impl Every {
    /// How long it may go without a run: twice its interval, 30 days where that cannot be read.
    pub(super) fn limit(self) -> Option<i64> {
        match self {
            Self::Seconds(seconds) => Some(seconds * 2),
            Self::Unknown => Some(30 * DAY),
            Self::Event => None,
        }
    }

    /// "it is due every 7 days and " in front of what was seen, or nothing.
    pub(super) fn due(self) -> String {
        let Self::Seconds(seconds) = self else { return "it ".to_string() };
        let (n, one, many) = match seconds {
            s if s % DAY == 0 => (s / DAY, "day", "days"),
            s if s % 3600 == 0 => (s / 3600, "hour", "hours"),
            s => ((s / 60).max(1), "minute", "minutes"),
        };
        if n == 1 { format!("it is due every {one} and ") } else { format!("it is due every {n} {many} and ") }
    }
}

/// The values a field of a crontab line allows, or nothing where it cannot be read.
fn field(text: &str, min: u32, max: u32, names: &[&str]) -> Option<BTreeSet<u32>> {
    let number = |word: &str| -> Option<u32> {
        let lower = word.to_ascii_lowercase();
        let n = match names.iter().position(|name| *name == lower) {
            Some(at) => u32::try_from(at).ok()? + min,
            None => word.parse().ok()?,
        };
        // Sunday is 0 and 7
        let n = if max == 6 && n == 7 { 0 } else { n };
        (min..=max).contains(&n).then_some(n)
    };
    let mut out = BTreeSet::new();
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, step.parse::<usize>().ok().filter(|s| *s > 0)?),
            None => (part, 1),
        };
        let (from, to) = match range.split_once('-') {
            _ if range == "*" => (min, max),
            Some((from, to)) => (number(from)?, number(to)?),
            None if part.contains('/') => (number(range)?, max),
            None => (number(range)?, number(range)?),
        };
        if from > to {
            return None;
        }
        out.extend((from..=to).step_by(step));
    }
    Some(out)
}

/// The longest wait between two of the values, going round; nothing where every value is allowed.
fn gap(values: &BTreeSet<u32>, size: u32) -> Option<i64> {
    if values.len() >= size as usize {
        return None;
    }
    let all: Vec<u32> = values.iter().copied().collect();
    let first = *all.first()?;
    let round = first + size - all.last()?;
    Some(i64::from(all.windows(2).map(|pair| pair[1] - pair[0]).chain([round]).max().unwrap_or(size)))
}

/// How often cron runs a line with this schedule: the longest wait between two runs.
pub(super) fn cron_every(schedule: &str) -> Every {
    match schedule {
        "@reboot" => return Every::Event,
        "@hourly" => return Every::Seconds(3600),
        "@daily" | "@midnight" => return Every::Seconds(DAY),
        "@weekly" => return Every::Seconds(7 * DAY),
        "@monthly" => return Every::Seconds(31 * DAY),
        "@yearly" | "@annually" => return Every::Seconds(366 * DAY),
        _ => {}
    }
    let fields: Vec<&str> = schedule.split_whitespace().collect();
    let &[minute, hour, day, month, weekday] = fields.as_slice() else { return Every::Unknown };
    let months = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let weekdays = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
    let read = (|| {
        Some((
            gap(&field(minute, 0, 59, &[])?, 60),
            gap(&field(hour, 0, 23, &[])?, 24),
            gap(&field(day, 1, 31, &[])?, 31),
            gap(&field(month, 1, 12, &months)?, 12),
            gap(&field(weekday, 0, 6, &weekdays)?, 7),
        ))
    })();
    let Some((minutes, hours, days, months, weekdays)) = read else { return Every::Unknown };
    // cron runs a line on the day of the month or the day of the week, whichever comes first
    let days = match (days, weekdays) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    Every::Seconds(match (months, days, hours, minutes) {
        (Some(months), ..) => months * 31 * DAY,
        (_, Some(days), ..) => days * DAY,
        (_, _, Some(hours), _) => hours * 3600,
        (.., Some(minutes)) => minutes * 60,
        _ => 60,
    })
}

/// A time span as systemd writes it (`15min`, `1h 30min`, `90`).
fn span(text: &str) -> Option<i64> {
    let mut total = 0;
    let mut rest = text.trim();
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        let n: i64 = rest[..digits].parse().ok()?;
        rest = rest[digits..].trim_start();
        let letters = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
        total += n * match &rest[..letters] {
            "" | "s" | "sec" | "second" | "seconds" => 1,
            "m" | "min" | "minute" | "minutes" => 60,
            "h" | "hr" | "hour" | "hours" => 3600,
            "d" | "day" | "days" => DAY,
            "w" | "week" | "weeks" => 7 * DAY,
            _ => return None,
        };
        rest = rest[letters..].trim_start();
    }
    (total > 0).then_some(total)
}

/// How often a calendar expression of a timer comes round: its words, and one time on every day or
/// on one day of the week. Anything else is not read.
fn calendar(text: &str) -> Option<i64> {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let named = match lower.as_str() {
        "minutely" => 60,
        "hourly" => 3600,
        "daily" => DAY,
        "weekly" => 7 * DAY,
        "monthly" => 31 * DAY,
        "quarterly" => 92 * DAY,
        "semiannually" => 184 * DAY,
        "yearly" | "annually" => 366 * DAY,
        _ => 0,
    };
    if named > 0 {
        return Some(named);
    }
    let mut words: Vec<&str> = lower.split_whitespace().collect();
    let weekday = words.first().is_some_and(|w| w.chars().all(|c| c.is_ascii_alphabetic()));
    if weekday {
        words.remove(0);
    }
    if words.first() == Some(&"*-*-*") {
        words.remove(0);
    }
    let time = match words.as_slice() {
        [] => true,
        [time] => {
            let parts: Vec<&str> = time.split(':').collect();
            (2..=3).contains(&parts.len())
                && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        }
        _ => false,
    };
    time.then_some(if weekday { 7 * DAY } else { DAY })
}

/// How often a timer or path unit starts its service.
pub(super) fn timer_every(values: &dyn Fn(&str) -> Vec<String>) -> Every {
    let calendars = values("OnCalendar");
    let spans: Vec<String> = ["OnUnitActiveSec", "OnUnitInactiveSec"].iter().flat_map(|key| values(key)).collect();
    if calendars.is_empty() && spans.is_empty() {
        return Every::Event;
    }
    let read = calendars.iter().map(|v| calendar(v)).chain(spans.iter().map(|v| span(v)));
    read.collect::<Option<Vec<i64>>>().and_then(|all| all.into_iter().min()).map_or(Every::Unknown, Every::Seconds)
}

/// What a job needs: read from its own lines, and from them with the scripts they start.
#[derive(Debug, Default)]
pub(super) struct Job {
    /// The command lines it runs.
    pub commands: Vec<String>,
    /// Paths it says must be there (a unit's working directory, its environment file, its condition).
    pub paths: Vec<String>,
    /// The users it runs as.
    pub users: Vec<String>,
    /// Its own text with that of the scripts it starts.
    pub all: String,
}

/// What there is on the machine to name.
pub(super) struct Known<'a> {
    host: &'a dyn Host,
    /// The names and ids of every container, running or not; empty where Docker did not answer.
    containers: Vec<String>,
    users: BTreeSet<String>,
    /// systemd's own directory of units is there: a unit in none of the directories is gone.
    units: bool,
}

fn plain(word: &str, also: &str) -> bool {
    !word.is_empty()
        && word.starts_with(|c: char| c.is_ascii_alphanumeric())
        && word.chars().all(|c| c.is_ascii_alphanumeric() || also.contains(c))
}

/// The words of every line that is not a comment, without their quotes.
fn lines(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines().filter(|line| !line.trim_start().starts_with('#')).map(|line| {
        line.split_whitespace().map(|word| word.trim_matches(['"', '\'', '(', ')', '`'])).collect::<Vec<_>>()
    })
}

/// A command line without where its output goes.
fn without_redirects(command: &str) -> String {
    let mut out = String::new();
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '>' {
            out.push(c);
            continue;
        }
        // `2>` and `&>`: the digit or sign before belongs to it
        if out.ends_with(|c: char| c.is_ascii_digit() || c == '&') {
            out.pop();
        }
        while chars.next_if(|c| *c == '>' || *c == '&' || c.is_whitespace()).is_some() {}
        while chars.next_if(|c| !c.is_whitespace()).is_some() {}
    }
    out
}

impl<'a> Known<'a> {
    pub(super) fn read(host: &'a dyn Host, containers: &[Value]) -> Self {
        let containers = containers
            .iter()
            .flat_map(|c| [c["Name"].as_str(), c["Id"].as_str()])
            .flatten()
            .map(|name| name.trim_start_matches('/').to_string())
            .filter(|name| !name.is_empty())
            .collect();
        let users = host
            .read_to_string(Path::new("/etc/passwd"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.split(':').next().map(str::to_string))
            .collect();
        let units = ["/usr/lib/systemd/system", "/lib/systemd/system"].iter().any(|dir| host.exists(Path::new(dir)));
        Self { host, containers, users, units }
    }

    /// Whether a path can be judged at all, and is not there.
    fn missing(&self, path: &str) -> bool {
        let top = path.trim_start_matches('/').split('/').next().unwrap_or_default();
        !path.contains(['$', '*', '?', '%', '{', '}', '~', '\\', '['])
            && !COME_AND_GO.iter().any(|dir| under(path, dir))
            // a word that only looks like a path (`/pattern/` of sed) starts at no directory
            && path.trim_start_matches('/') != top
            && self.host.exists(&Path::new("/").join(top))
            && !self.host.exists(Path::new(path))
    }

    /// Whether systemd has a unit of this name; nothing where its directories are not there to ask.
    pub(super) fn unit_gone(&self, unit: &str) -> bool {
        // an instance of a template is made from the template
        let file = match unit.split_once('@') {
            Some((stem, rest)) => format!("{stem}@.{}", rest.rsplit('.').next().unwrap_or("service")),
            None => unit.to_string(),
        };
        let stem = unit.rsplit_once('.').map_or(unit, |(stem, _)| stem);
        self.units
            && !UNIT_DIRS.iter().any(|dir| self.host.exists(&Path::new(dir).join(&file)))
            && !self.host.exists(&Path::new("/etc/init.d").join(stem))
    }

    fn user_gone(&self, user: &str) -> bool {
        !self.users.is_empty() && plain(user, "_.-") && user.parse::<u64>().is_err() && !self.users.contains(user)
    }

    /// The first thing the job names that is gone, in words; nothing where all of it is there.
    pub(super) fn gone(&self, job: &Job) -> Option<String> {
        for command in &job.commands {
            let command = without_redirects(command);
            let words: Vec<&str> = command
                .split_whitespace()
                .skip_while(|word| word.split_once('=').is_some_and(|(name, _)| plain(name, "_")))
                .map(|word| word.trim_matches(['"', '\'']))
                .collect();
            let Some(first) = words.first().copied() else { continue };
            if first.starts_with('/') && self.missing(first) {
                return Some(format!("its command {first} is missing"));
            }
            let shells = ["sh", "bash", "dash", "zsh", "python", "python3", "perl", "ruby", "node", "php"];
            let script = shells
                .contains(&first.rsplit('/').next().unwrap_or_default())
                .then(|| words[1..].iter().find(|word| !word.starts_with('-')).copied())
                .flatten();
            // a line that tests for something may name what is not there on purpose
            if ["[ ", "test ", "||", "if ", "! "].iter().any(|word| command.contains(word)) {
                continue;
            }
            for path in paths_in(&command) {
                if path != first && self.missing(&path) {
                    return Some(if script == Some(path.as_str()) {
                        format!("its script {path} is missing")
                    } else {
                        format!("it names {path}, which is gone")
                    });
                }
            }
        }
        if let Some(path) = job.paths.iter().find(|path| self.missing(path)) {
            return Some(format!("it names {path}, which is gone"));
        }
        if let Some(user) = job.users.iter().find(|user| self.user_gone(user)) {
            return Some(format!("it runs as the user {user}, who is gone"));
        }
        for words in lines(&job.all) {
            for (at, word) in words.iter().enumerate() {
                let rest = &words[at + 1..];
                let found = match word.rsplit('/').next().unwrap_or_default() {
                    "sudo" | "runuser" => match rest {
                        ["-u", user, ..] if self.user_gone(user) => {
                            Some(format!("it runs as the user {user}, who is gone"))
                        }
                        _ => None,
                    },
                    "docker" => {
                        self.container(rest).map(|name| format!("it names the container {name}, which is gone"))
                    }
                    "systemctl" => self.unit(rest).map(|name| format!("it names the unit {name}, which is gone")),
                    _ => None,
                };
                if found.is_some() {
                    return found;
                }
            }
        }
        None
    }

    /// The container a `docker` command is for, if there is none of that name.
    fn container(&self, words: &[&str]) -> Option<String> {
        let (verb, rest) = words.split_first()?;
        let (flags, with_value): (&[&str], &[&str]) = match *verb {
            "exec" => (
                &["-i", "-t", "-d", "-it", "-ti", "-T", "--interactive", "--tty", "--detach", "--privileged"],
                &["-u", "--user", "-e", "--env", "-w", "--workdir", "--env-file"],
            ),
            "restart" | "stop" => (&[], &["-t", "--time", "-s", "--signal"]),
            "kill" => (&[], &["-s", "--signal"]),
            "logs" => (&["-f", "--follow", "-t", "--timestamps"], &["-n", "--tail", "--since", "--until"]),
            "start" => (&["-a", "-i", "--attach", "--interactive"], &[]),
            _ => return None,
        };
        let mut rest = rest.iter();
        while let Some(word) = rest.next() {
            if with_value.contains(word) {
                rest.next();
            } else if word.starts_with('-') {
                // a flag this does not know may take the next word: nothing is said then
                if !flags.contains(word) && !word.contains('=') {
                    return None;
                }
            } else {
                let there = self.containers.iter().any(|c| c == word || (word.len() >= 12 && c.starts_with(word)));
                return (!self.containers.is_empty() && plain(word, "_.-") && !there).then(|| (*word).to_string());
            }
        }
        None
    }

    /// The first unit a `systemctl` command is for that systemd does not have.
    fn unit(&self, words: &[&str]) -> Option<String> {
        let mut words = words.iter().filter(|word| !word.starts_with('-'));
        let verbs = ["start", "stop", "restart", "reload", "try-restart", "reload-or-restart", "kill", "is-active"];
        if !verbs.contains(words.next()?) {
            return None;
        }
        for word in words {
            let word = word.trim_end_matches(';');
            if !plain(word, "@_.:-") {
                break;
            }
            let unit = if word.contains('.') { word.to_string() } else { format!("{word}.service") };
            if [".service", ".timer", ".socket"].iter().any(|kind| unit.ends_with(kind)) && self.unit_gone(&unit) {
                return Some(unit);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_often_a_crontab_line_is_due() {
        assert_eq!(cron_every("15 3 * * *"), Every::Seconds(DAY));
        assert_eq!(cron_every("0 6 * * 1"), Every::Seconds(7 * DAY));
        assert_eq!(cron_every("0 6 * * mon-fri"), Every::Seconds(3 * DAY));
        assert_eq!(cron_every("*/10 * * * *"), Every::Seconds(600));
        assert_eq!(cron_every("5-55/10 * * * *"), Every::Seconds(600));
        assert_eq!(cron_every("0 */6 * * *"), Every::Seconds(6 * 3600));
        assert_eq!(cron_every("0 0 1 * *"), Every::Seconds(31 * DAY));
        assert_eq!(cron_every("0 0 1 jan *"), Every::Seconds(12 * 31 * DAY));
        assert_eq!(cron_every("* * * * *"), Every::Seconds(60));
        assert_eq!(cron_every("@reboot"), Every::Event);
        assert_eq!(cron_every("0 0 L * *"), Every::Unknown);
    }

    #[test]
    fn how_often_a_timer_is_due() {
        let timer = |key: &'static str, value: &'static str| {
            timer_every(&move |asked: &str| if asked == key { vec![value.to_string()] } else { Vec::new() })
        };
        assert_eq!(timer("OnCalendar", "daily"), Every::Seconds(DAY));
        assert_eq!(timer("OnCalendar", "*-*-* 03:00:00"), Every::Seconds(DAY));
        assert_eq!(timer("OnCalendar", "Mon *-*-* 03:00"), Every::Seconds(7 * DAY));
        assert_eq!(timer("OnCalendar", "*:0/15"), Every::Unknown);
        assert_eq!(timer("OnUnitActiveSec", "1h 30min"), Every::Seconds(5400));
        assert_eq!(timer("OnBootSec", "5min"), Every::Event);
        assert_eq!(Every::Seconds(7 * DAY).due(), "it is due every 7 days and ");
        assert_eq!(Every::Seconds(DAY).limit(), Some(2 * DAY));
        assert_eq!(Every::Unknown.limit(), Some(30 * DAY));
    }

    #[test]
    fn where_the_output_goes_is_not_what_a_command_names() {
        assert_eq!(without_redirects("/usr/local/bin/a.sh >/dev/null 2>&1").trim(), "/usr/local/bin/a.sh");
        assert_eq!(without_redirects("a >> /srv/out.log b").split_whitespace().collect::<Vec<_>>(), ["a", "b"]);
    }
}
