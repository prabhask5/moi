//! `resources`: CPU, memory, swap, CPU temperature, OOM kills. Containers that restart are the
//! services check's.
//! The message is a contract (`tests/check-cases/resources/`).

use std::path::Path;
use std::time::Duration;

use super::{Check, Cx, Memory, Outcome, kernel_log};
use crate::config::Config;
use crate::host::Host;
use crate::talk::Steps;

pub(crate) struct Resources;

/// hwmon drivers that report the CPU's own temperature.
const CPU_SENSORS: [&str; 5] = ["coretemp", "k10temp", "zenpower", "cpu_thermal", "acpitz"];

/// The kernel's CPU counters since the boot: everything, and the part that was idle.
pub(crate) fn cpu_counters(host: &dyn Host) -> Option<(u64, u64)> {
    let stat = host.read_to_string(Path::new("/proc/stat")).ok()?;
    let fields: Vec<u64> =
        stat.lines().next()?.split_whitespace().skip(1).take(8).map(|f| f.parse().unwrap_or(0)).collect();
    let field = |i: usize| fields.get(i).copied().unwrap_or(0);
    Some((fields.iter().sum(), field(3) + field(4)))
}

/// How busy the CPU was between two readings of [`cpu_counters`]; `None` when no time passed.
pub(crate) fn cpu_percent(before: (u64, u64), now: (u64, u64)) -> Option<u64> {
    let dt = now.0.checked_sub(before.0).filter(|dt| *dt > 0)?;
    let di = now.1.saturating_sub(before.1).min(dt);
    Some(100 * (dt - di) / dt)
}

/// A line of `/proc/meminfo`, in kB; 0 where the machine does not say.
fn meminfo(host: &dyn Host) -> impl Fn(&str) -> u64 {
    let text = host.read_to_string(Path::new("/proc/meminfo")).unwrap_or_default();
    move |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    }
}

/// Memory and swap in use, in percent; `None` for what the machine does not have or say.
pub(crate) fn memory_percent(host: &dyn Host) -> (Option<u64>, Option<u64>) {
    let kb = meminfo(host);
    let used = |total: u64, free: u64| (100 * total.saturating_sub(free)).checked_div(total);
    (used(kb("MemTotal:"), kb("MemAvailable:")), used(kb("SwapTotal:"), kb("SwapFree:")))
}

/// The memory a program could take now without anything else giving way, in MB; `None` where the machine
/// does not say.
pub(crate) fn memory_available(host: &dyn Host) -> Option<u64> {
    Some(meminfo(host)("MemAvailable:") / 1024).filter(|mb| *mb > 0)
}

/// From how much read back from swap a second the server is held up by it, in MB.
const SWAP_BUSY: u64 = 1;
/// … and for how long: a program that comes back after hours reads its memory once, which is what swap
/// is for. A round comes a few seconds early or late.
const SWAP_BUSY_FOR: i64 = 15 * 60;
const ROUND: i64 = 10;
/// A reading older than this says nothing of now.
const SWAP_OLD: i64 = 3600;

/// What the kernel has read back from swap since the boot, in bytes (`pswpin` counts pages of 4 KiB).
fn swapped_in(host: &dyn Host) -> Option<u64> {
    let vmstat = host.read_to_string(Path::new("/proc/vmstat")).ok()?;
    let pages: u64 = vmstat.lines().find_map(|line| line.strip_prefix("pswpin "))?.trim().parse().ok()?;
    pages.checked_mul(4096)
}

/// How fast swap is read back, in MB a second, once it has been [`SWAP_BUSY`] or more for
/// [`SWAP_BUSY_FOR`]. The check's memory holds the last reading and since when it is busy.
fn swap_busy(host: &dyn Host, memory: &mut Memory) -> Option<(u64, i64)> {
    let now = crate::host::unix_seconds(host.now());
    let read = swapped_in(host)?;
    let last = memory.values.get("swap_in").and_then(|kept| {
        let mut parts = kept.split(' ').map(str::parse::<i64>);
        Some((parts.next()?.ok()?, u64::try_from(parts.next()?.ok()?).ok()?, parts.next()?.ok()?))
    });
    let mut since = 0;
    let mut rate = 0;
    if let Some((at, before, busy_since)) = last
        && let Some(passed) = u64::try_from(now - at).ok().filter(|s| *s > 0 && now - at <= SWAP_OLD)
        && let Some(more) = read.checked_sub(before)
    {
        rate = more / passed / 1_000_000;
        if rate >= SWAP_BUSY {
            since = if busy_since > 0 { busy_since } else { at };
        }
    }
    memory.values.insert("swap_in".to_string(), format!("{now} {read} {since}"));
    let held = now - since;
    (since > 0 && held >= SWAP_BUSY_FOR - ROUND).then_some((rate, (held + ROUND) / 60))
}

/// Below this much memory taken, in percent, the server lacks none, whatever comes back from swap.
const MEMORY_SHORT: u64 = 50;
/// From this share of the last five minutes in which a program waited for memory, in percent, they are held
/// up by it.
const MEMORY_WAITS: f64 = 10.0;

/// The share of the last five minutes in which at least one program waited for memory, in percent (the
/// kernel's `some avg300`); `None` where the kernel does not count it.
fn memory_waits(host: &dyn Host) -> Option<f64> {
    let pressure = host.read_to_string(Path::new("/proc/pressure/memory")).ok()?;
    let some = pressure.lines().find_map(|line| line.strip_prefix("some "))?;
    some.split_whitespace().find_map(|field| field.strip_prefix("avg300="))?.parse().ok()
}

/// Whether the server is short of memory while swap is read back. How much is taken does not tell alone: a
/// server can thrash with two fifths of it available, and have as much taken while nothing waits.
fn memory_short(host: &dyn Host, taken: u64) -> bool {
    taken >= MEMORY_SHORT && memory_waits(host).is_none_or(|waits| waits >= MEMORY_WAITS)
}

/// What the message says of a swap that holds the server up; the screen and `moi doctor` know it by this.
pub(crate) const SWAP_READ_BACK: &str = "swap read back at ";

/// How eagerly the kernel moves programs' memory to swap (`vm.swappiness`).
fn swappiness(host: &dyn Host) -> Option<u32> {
    host.read_to_string(Path::new("/proc/sys/vm/swappiness")).ok()?.trim().parse().ok()
}

/// The swappiness that suits a server with a virtual machine or large apps: memory is swapped only once
/// there is little left.
const SWAPPINESS: u32 = 10;
/// Late in the order the system reads them in, so that no other file sets it again.
const SWAPPINESS_FILE: &str = "/etc/sysctl.d/99-swappiness.conf";

/// The setting that would help a server held up by its swap, in a few words; `None` where it is set
/// already and only less memory in use helps.
pub(crate) fn swappiness_helps(host: &dyn Host) -> Option<String> {
    let now = swappiness(host).filter(|now| *now > SWAPPINESS)?;
    Some(format!("vm.swappiness is {now}, and {SWAPPINESS} keeps programs out of swap"))
}

/// What to do about a swap that is read back all the time, for `moi doctor`. moi changes no setting of the
/// kernel by itself.
pub(crate) fn swap_steps(host: &dyn Host) -> Steps {
    let (check, fails) = (
        "after fifteen minutes, `moi check resources` says OK",
        "the server needs more memory than it has: run less at once (`moi` shows what runs), or add memory",
    );
    let title = "On this server: programs wait for their memory to come back from swap";
    let why = "part of what runs lies on the disk instead of in memory, and is read back all the time: that makes everything slow";
    let Some(now) = swappiness(host).filter(|now| *now > SWAPPINESS) else {
        return Steps::new(title, check, fails).why(why).step(
            "Run less at once, or add memory: vm.swappiness, the setting that keeps programs out of swap, is low already.",
        );
    };
    Steps::new(title, check, fails)
        .why(why)
        .at(
            format!("Set vm.swappiness, how eagerly the system moves programs to swap, from {now} to {SWAPPINESS}, and have it set at every boot:"),
            format!("echo 'vm.swappiness = {SWAPPINESS}' | sudo tee {SWAPPINESS_FILE} && sudo sysctl -p {SWAPPINESS_FILE}"),
        )
        .step(format!("To go back later: delete {SWAPPINESS_FILE} and restart the server."))
}

/// The hottest reading of the CPU's own sensor driver, in °C.
pub(crate) fn cpu_temperature(host: &dyn Host) -> Option<i64> {
    let read = |p: &str| host.read_to_string(Path::new(p)).unwrap_or_default();
    let mut temp: Option<i64> = None;
    for hwmon in host.read_dir(Path::new("/sys/class/hwmon")).unwrap_or_default() {
        let dir = format!("/sys/class/hwmon/{hwmon}");
        if !CPU_SENSORS.contains(&read(&format!("{dir}/name")).trim()) {
            continue;
        }
        for file in host.read_dir(Path::new(&dir)).unwrap_or_default() {
            if file.starts_with("temp")
                && file.ends_with("_input")
                && let Ok(milli) = read(&format!("{dir}/{file}")).trim().parse::<i64>()
            {
                temp = Some(temp.map_or(milli / 1000, |t| t.max(milli / 1000)));
            }
        }
    }
    temp
}

impl Check for Resources {
    fn name(&self) -> String {
        "resources".to_string()
    }

    fn timeout(&self, config: &Config) -> Duration {
        config.checks.resources.common.timeout.as_duration()
    }

    fn interval(&self, config: &Config) -> Duration {
        config.checks.resources.common.interval.as_duration()
    }

    fn monitor(&self, config: &Config) -> Option<String> {
        crate::monitors::check_monitor(config, "resources")
    }

    fn run(&self, cx: &Cx, memory: &mut Memory) -> Outcome {
        let settings = &cx.config.checks.resources;
        let host = cx.host.as_ref();
        let (mut bad, mut info) = (String::new(), String::new());
        // "for 10+ min": how long a sustained condition has held when it is first reported
        let held = |runs: u32| u64::from(runs) * settings.common.interval.as_secs() / 60;
        let minutes = held(settings.sustain_runs);

        // CPU: the difference of the kernel's counters since the previous run is the true average
        let (total, idle) = cpu_counters(host).unwrap_or_default();
        let mut cpu = None;
        if let Some((prev_total, prev_idle)) = memory.values.get("cpu").and_then(|v| {
            let (a, b) = v.split_once(' ')?;
            Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?))
        }) && total > prev_total
        {
            let percent = cpu_percent((prev_total, prev_idle), (total, idle)).unwrap_or(0);
            info.push_str(&format!("CPU {percent}%, "));
            cpu = Some(percent);
        }
        memory.values.insert("cpu".to_string(), format!("{total} {idle}"));

        // RAM and swap
        let (mem, swap) = memory_percent(host);
        let mem = mem.unwrap_or(0);
        info.push_str(&format!("RAM {mem}%, "));
        if let Some(swap) = swap {
            // full is not a problem: what lies in swap and is not needed is well there. Reading it back is
            // one only while memory is short: with room left, programs that were idle just come back
            let busy = swap_busy(host, memory);
            if let Some((rate, minutes)) = busy.filter(|_| memory_short(host, mem)) {
                bad.push_str(&format!("{SWAP_READ_BACK}{rate} MB/s for {minutes}+ min (memory pressure) "));
            }
            let idle = if busy.is_none() && swap >= u64::from(settings.swap_limit) { " idle" } else { "" };
            info.push_str(&format!("swap {swap}%{idle}, "));
        }

        // CPU temperature: the hottest reading of the CPU's own sensor driver
        let temp = cpu_temperature(host);
        if let Some(t) = temp {
            info.push_str(&format!("CPU {t}C, "));
        }

        // Sustained conditions alert only once they have held for `sustain_runs` runs in a row
        let runs = settings.sustain_runs;
        let cpu_hot = cpu.is_some_and(|c| c >= u64::from(settings.cpu_limit));
        // a build keeps every core busy for a while, and that is what they are for
        let cpu_runs = settings.cpu_sustain_runs;
        if memory.sustain("cpu", cpu_hot, cpu_runs) {
            bad.push_str(&format!("CPU {}% for {}+ min ", cpu.unwrap_or(0), held(cpu_runs)));
        }
        if memory.sustain("mem", mem >= u64::from(settings.mem_limit), runs) {
            bad.push_str(&format!("RAM {mem}% for {minutes}+ min "));
        }
        if memory.sustain("temp", temp.is_some_and(|t| t >= i64::from(settings.temp_limit)), runs) {
            bad.push_str(&format!("CPU {}C for {minutes}+ min ", temp.unwrap_or(0)));
        }

        // Out-of-memory kills since the last run
        let oom = lack_of_memory(&kernel_log(host, settings.oom_window.as_duration()));
        if oom > 0 {
            bad.push_str(&format!(
                "kernel killed processes for lack of memory ({oom} events; journalctl -k --since -10min) "
            ));
        }

        let info = info.strip_suffix(", ").unwrap_or(&info);
        if bad.is_empty() {
            Outcome::up(format!("OK: {info}"))
        } else {
            Outcome::down(format!("Problem: {bad}| {info}"))
        }
    }
}

/// How many lines of the kernel log (lower-cased) tell of a process killed for lack of memory. What a chat's
/// root command met is its own limit, not the server's end of memory, and the chat was told: the kernel names
/// the limit in the middle one of three lines, and the process in it and in the one after.
fn lack_of_memory(log: &[String]) -> usize {
    let tells = |l: &str| l.contains("out of memory") || l.contains("oom-kill") || l.contains("killed process");
    let own = format!("oom_memcg=/system.slice/{}", crate::mcp::jobs::SCOPE);
    let mut counted: Vec<&str> = Vec::new();
    let mut killed: Vec<String> = Vec::new();
    for line in log.iter().map(String::as_str).filter(|l| tells(l)) {
        if line.contains(&own) {
            if counted.last().is_some_and(|l| l.contains("invoked oom-killer")) {
                counted.pop();
            }
            if let Some((_, pid)) = line.rsplit_once(",pid=") {
                killed.push(format!("killed process {} ", pid.split(',').next().unwrap_or(pid)));
            }
        } else if let Some(at) = killed.iter().position(|k| line.contains(k.as_str())) {
            killed.remove(at);
        } else {
            counted.push(line);
        }
    }
    counted.len()
}
