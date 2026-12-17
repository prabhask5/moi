//! The server's time zone: devbox's reader of the zoneinfo file (TZif, RFC 8536), so that moi and devbox
//! read it one way and say a time alike, local with the zone's name (`21:05 EST`). Schedules such as
//! "03:30" mean local time, daylight saving included. No time-zone database is compiled in.

use crate::host::Host;

pub use devbox_core::zone::Zone;

/// The zone of this machine: `/usr/share/zoneinfo/<name>` for its configured name, else
/// `/etc/localtime` itself, else UTC.
pub fn load(host: &dyn Host) -> Zone {
    Zone::load_with(&|path| host.read(path).ok())
}
