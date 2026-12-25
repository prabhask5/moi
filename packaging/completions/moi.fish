# Print an optspec for argparse to handle cmd's options that are independent of any subcommand.
function __fish_moi_global_optspecs
    string join \n config= secrets= json q/quiet h/help V/version
end

function __fish_moi_needs_command
    # Figure out if the current invocation already has a command.
    set -l cmd (commandline -opc)
    set -e cmd[1]
    argparse -s (__fish_moi_global_optspecs) -- $cmd 2>/dev/null
    or return
    if set -q argv[1]
        # Also print the command, so this can be used to figure out what it is.
        echo $argv[1]
        return 1
    end
    return 0
end

function __fish_moi_using_subcommand
    set -l cmd (__fish_moi_needs_command)
    test -z "$cmd"
    and return 1
    contains -- $cmd[1] $argv
end

complete -c moi -n "__fish_moi_needs_command" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_needs_command" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_needs_command" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_needs_command" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_needs_command" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_needs_command" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_needs_command" -f -a "init" -d 'Discover the server, write config, install the service, take the first snapshot'
complete -c moi -n "__fish_moi_needs_command" -f -a "snapshot" -d 'Capture the full server state into the versioned state dir'
complete -c moi -n "__fish_moi_needs_command" -f -a "log" -d 'Every change moi made (what, before → after, why, the copy and the undo) and the snapshots'
complete -c moi -n "__fish_moi_needs_command" -f -a "archive" -d 'What moi kept before it removed or replaced something, and emptying it for good'
complete -c moi -n "__fish_moi_needs_command" -f -a "undo" -d 'Undo a change moi made, by the code its undo names (without one: what can be undone)'
complete -c moi -n "__fish_moi_needs_command" -f -a "diff" -d 'Show what changed in a snapshot (default: the latest)'
complete -c moi -n "__fish_moi_needs_command" -f -a "context" -d 'Regenerate CONTEXT.md for AI assistants, or share it with an expiring link'
complete -c moi -n "__fish_moi_needs_command" -f -a "notes" -d 'Edit your notes merged into CONTEXT.md'
complete -c moi -n "__fish_moi_needs_command" -f -a "audit" -d 'Find what is not backed up, not restorable, lost on reboot, or on the wrong disk'
complete -c moi -n "__fish_moi_needs_command" -f -a "clean" -d 'Show what is left over that is nobody\'s and how it goes, and remove it now after a yes'
complete -c moi -n "__fish_moi_needs_command" -f -a "keep" -d 'Keep something that is left over as yours: the cleanup leaves it from then on'
complete -c moi -n "__fish_moi_needs_command" -f -a "data" -d 'The data that can be had again: list it, declare a path, keep one in the backup, take either back'
complete -c moi -n "__fish_moi_needs_command" -f -a "check" -d 'Run health checks'
complete -c moi -n "__fish_moi_needs_command" -f -a "monitors" -d 'Uptime Kuma monitors'
complete -c moi -n "__fish_moi_needs_command" -f -a "backup" -d 'Back up databases and identity data locally and off-site'
complete -c moi -n "__fish_moi_needs_command" -f -a "updates" -d 'The images of your containers: which ones moi keeps up to date, and what is newer. moi updates each night, after the backup: it copies what an app keeps, waits until the app is well on its new image, and puts everything back if it is not'
complete -c moi -n "__fish_moi_needs_command" -f -a "push" -d 'Upload the encrypted state bundle off-site'
complete -c moi -n "__fish_moi_needs_command" -f -a "pull" -d 'Download the latest state bundle (on a new machine)'
complete -c moi -n "__fish_moi_needs_command" -f -a "restore" -d 'Rebuild this machine from a state bundle and the data backup'
complete -c moi -n "__fish_moi_needs_command" -f -a "verify" -d 'Check that everything that should run, runs (also after every boot)'
complete -c moi -n "__fish_moi_needs_command" -f -a "boot" -d 'The stacks moi brings up after a boot: list them, take one off or put one back'
complete -c moi -n "__fish_moi_needs_command" -f -a "recovery-card" -d 'Print what you must keep outside the server to rebuild it'
complete -c moi -n "__fish_moi_needs_command" -f -a "firewall" -d 'Host firewall rules managed by moi'
complete -c moi -n "__fish_moi_needs_command" -f -a "config" -d 'Configuration'
complete -c moi -n "__fish_moi_needs_command" -f -a "secret" -d 'Set, list and unset secrets in secrets.toml without editing it'
complete -c moi -n "__fish_moi_needs_command" -f -a "status" -d 'Daemon status, last results and next scheduled jobs'
complete -c moi -n "__fish_moi_needs_command" -f -a "doctor" -d 'What this system is, and which parts of moi work on it; offers to install what is missing'
complete -c moi -n "__fish_moi_needs_command" -f -a "daemon" -d 'Run the daemon (used by moi.service)'
complete -c moi -n "__fish_moi_needs_command" -f -a "uninstall" -d 'Remove moi, then ask about each thing it made outside itself, and whether its history and archive go too'
complete -c moi -n "__fish_moi_needs_command" -f -a "ssh" -d 'SSH to this server itself from anywhere, through a tunnel (keys for the devbox: `moi devbox ssh`)'
complete -c moi -n "__fish_moi_needs_command" -f -a "cloudflare" -d 'What moi has at Cloudflare: the tunnel, its rules, records, applications and policies'
complete -c moi -n "__fish_moi_needs_command" -f -a "route" -d 'Names for the apps: one on the LAN for every container with a page, public ones by `route add`'
complete -c moi -n "__fish_moi_needs_command" -f -a "certificate" -d 'The certificate for the names that are answered at home: what there is, or a new one now'
complete -c moi -n "__fish_moi_needs_command" -f -a "devbox" -d 'Set up and run a devbox (devbox\'s own commands, with moi\'s firewall and records)'
complete -c moi -n "__fish_moi_needs_command" -f -a "mcp" -d 'moi\'s connector for Claude and ChatGPT: what a session may run, and its grants'
complete -c moi -n "__fish_moi_needs_command" -f -a "completions" -d 'Print a shell completion script (bash, zsh, fish)'
complete -c moi -n "__fish_moi_needs_command" -f -a "screen" -d 'How the server is, at a glance: what `moi` shows without a command'
complete -c moi -n "__fish_moi_needs_command" -f -a "man" -d 'Print the man page (roff)'
complete -c moi -n "__fish_moi_needs_command" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand init" -l network -d 'The Docker network the proxy and the containers with a web page share (made if it is not there)' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l backup-dir -d 'Switch backups on, with the nightly archive in this directory' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l ending -d 'What names on the home network end in (`home`, `lan`, `internal`, …); asked when left out' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l domain -d 'Your domain at Cloudflare for public names (`none`: no public names); asked when left out' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l kuma-user -d 'The user moi makes in a new Uptime Kuma [default: admin]' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l alerts -d 'How this server tells you when something is wrong: email, phone, both or none' -r -f -a "email\t''
phone\t''
both\t''
none\t''"
complete -c moi -n "__fish_moi_using_subcommand init" -l notification -d 'A notification that is in Uptime Kuma already, to use as it is (may be given more than once)' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l email-provider -d 'The mail service: resend, brevo, smtp2go, mailjet, gmail, or other with --smtp-host' -r -f -a "resend\t''
brevo\t''
smtp2go\t''
mailjet\t''
gmail\t''
other\t''"
complete -c moi -n "__fish_moi_using_subcommand init" -l email-key-file -d 'A file that holds the mail service\'s key or password and nothing else' -r -F
complete -c moi -n "__fish_moi_using_subcommand init" -l email-user -d 'The SMTP login, where the mail service gives each account its own' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l email-from -d 'The address alerts are sent from' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l email-to -d 'The address alerts are sent to' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l smtp-host -d 'Another mail server\'s name' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l smtp-port -d 'Another mail server\'s port [default: 465]' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l ntfy-server -d 'Your own ntfy server, in place of https://ntfy.sh' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l ntfy-token-file -d 'A file that holds the access token of your own ntfy server and nothing else' -r -F
complete -c moi -n "__fish_moi_using_subcommand init" -l watchdog-url-file -d 'A file that holds the ping address of a Healthchecks.io check and nothing else: the watchdog' -r -F
complete -c moi -n "__fish_moi_using_subcommand init" -l status-title -d 'The status page\'s title [default: the server\'s name and "status"]' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l status-description -d 'The line under the status page\'s title' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l status-footer -d 'The line at the bottom of the status page' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l status-name -d 'Give the status page this public name, open to anyone (a route of moi\'s; `none`: no public name)' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l homepage-weather -d 'The place for the weather on a new Homepage: a town\'s name, or `name,latitude,longitude`; `none`: no weather' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l homepage-cards -d 'With --no-homepage: what becomes of the cards moi wrote [default: remove]' -r -f -a "remove\t''
keep\t''"
complete -c moi -n "__fish_moi_using_subcommand init" -l homepage-install -d 'With --no-homepage: what becomes of a Homepage moi installed [default: keep]' -r -f -a "remove\t''
keep\t''"
complete -c moi -n "__fish_moi_using_subcommand init" -l beszel-email -d 'The email address of moi\'s login in Beszel\'s hub (a new hub gets it as its first user)' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l beszel-password-file -d 'A file that holds the password of that login in a hub that has users already, and nothing else' -r -F
complete -c moi -n "__fish_moi_using_subcommand init" -l beszel-name -d 'Reach Beszel from outside under this public name, for you alone (a route of moi\'s; `none`: only at home)' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l beszel-remove -d 'When turning Beszel off: `systems` removes this server and the devbox from the hub with their history, `all` the hub moi installed too' -r -f -a "systems\t''
all\t''"
complete -c moi -n "__fish_moi_using_subcommand init" -l adguard-user -d 'The user moi makes in a new AdGuard Home, or signs in as at one that is there [default: admin]' -r
complete -c moi -n "__fish_moi_using_subcommand init" -l adguard-password-file -d 'A file that holds the password of an AdGuard Home that is there and nothing else' -r -F
complete -c moi -n "__fish_moi_using_subcommand init" -l adguard-devices -d 'How the devices at home come to use AdGuard Home: the router hands out this server as DNS server, AdGuard Home hands out addresses itself (dhcp), or not now (none)' -r -f -a "router\t''
dhcp\t''
none\t''"
complete -c moi -n "__fish_moi_using_subcommand init" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand init" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand init" -l dry-run -d 'Print what was found and the configuration; write nothing'
complete -c moi -n "__fish_moi_using_subcommand init" -l yes -d 'Ask nothing: every question takes its default, and what has none is left open'
complete -c moi -n "__fish_moi_using_subcommand init" -l verbose -d 'At the start, every line of what each group holds, not one line for each'
complete -c moi -n "__fish_moi_using_subcommand init" -l proxy -d 'Install moi\'s own reverse proxy (Traefik, on ports 80 and 443) where none runs on this server'
complete -c moi -n "__fish_moi_using_subcommand init" -l no-proxy -d 'No reverse proxy of moi\'s: none is installed, and moi does not ask again'
complete -c moi -n "__fish_moi_using_subcommand init" -l login-screen -d 'Show moi\'s screen at login, in place of the system\'s text'
complete -c moi -n "__fish_moi_using_subcommand init" -l no-start -d 'Leave moi\'s daemon stopped where it is stopped (init says what stays undone)'
complete -c moi -n "__fish_moi_using_subcommand init" -l ask-catch-all -d 'Ask again whether moi\'s catch-all record at Cloudflare takes the place of the one you said stays yours'
complete -c moi -n "__fish_moi_using_subcommand init" -l no-kuma -d 'Do not install Uptime Kuma where none runs'
complete -c moi -n "__fish_moi_using_subcommand init" -l default-notifications -d 'Give moi\'s notifications to every monitor made in Uptime Kuma from now on, also by other tools'
complete -c moi -n "__fish_moi_using_subcommand init" -l no-watchdog -d 'No watchdog'
complete -c moi -n "__fish_moi_using_subcommand init" -l status-page -d 'Make the status page without asking'
complete -c moi -n "__fish_moi_using_subcommand init" -l no-status-page -d 'No status page'
complete -c moi -n "__fish_moi_using_subcommand init" -l kuma-own -d 'Install moi\'s own Uptime Kuma in place of one of yours (asked at a terminal where yours does not fit moi)'
complete -c moi -n "__fish_moi_using_subcommand init" -l homepage -d 'Keep a card in Homepage for every app with a name at home; installs Homepage where none runs'
complete -c moi -n "__fish_moi_using_subcommand init" -l no-homepage -d 'No Homepage: moi installs none, adds no card and touches none that is there'
complete -c moi -n "__fish_moi_using_subcommand init" -l homepage-own -d 'Install moi\'s own Homepage in place of one of yours (asked at a terminal where yours does not fit moi)'
complete -c moi -n "__fish_moi_using_subcommand init" -l beszel -d 'Beszel: this server\'s processor, memory, disks and containers over time (a hub that runs is used, else one is installed)'
complete -c moi -n "__fish_moi_using_subcommand init" -l no-beszel -d 'No Beszel; where moi set it up, turn it off again'
complete -c moi -n "__fish_moi_using_subcommand init" -l beszel-own-hub -d 'Install a hub of moi\'s own in place of one of yours (asked at a terminal where yours does not fit moi)'
complete -c moi -n "__fish_moi_using_subcommand init" -l no-adguard -d 'Do not install AdGuard Home where none runs'
complete -c moi -n "__fish_moi_using_subcommand init" -l free-port-53 -d 'Let moi switch off systemd-resolved\'s listener on port 53 when AdGuard Home cannot have the port'
complete -c moi -n "__fish_moi_using_subcommand init" -l adguard-own -d 'Install moi\'s own AdGuard Home in place of one of yours (asked at a terminal where yours does not fit moi)'
complete -c moi -n "__fish_moi_using_subcommand init" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand init" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand init" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand init" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand snapshot" -l state -d 'Override the state directory' -r -F
complete -c moi -n "__fish_moi_using_subcommand snapshot" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand snapshot" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand snapshot" -l push -d 'Push the state bundle afterwards (if changed)'
complete -c moi -n "__fish_moi_using_subcommand snapshot" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand snapshot" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand snapshot" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand snapshot" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand log" -s n -d 'Number of entries' -r
complete -c moi -n "__fish_moi_using_subcommand log" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand log" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand log" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand log" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand log" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand log" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand archive; and not __fish_seen_subcommand_from clean help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand archive; and not __fish_seen_subcommand_from clean help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand archive; and not __fish_seen_subcommand_from clean help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand archive; and not __fish_seen_subcommand_from clean help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand archive; and not __fish_seen_subcommand_from clean help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand archive; and not __fish_seen_subcommand_from clean help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand archive; and not __fish_seen_subcommand_from clean help" -f -a "clean" -d 'Remove what it holds for good, once you type delete'
complete -c moi -n "__fish_moi_using_subcommand archive; and not __fish_seen_subcommand_from clean help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand archive; and __fish_seen_subcommand_from clean" -l older-than -d 'Only what was kept longer ago than this: 30d, 12h, 2w' -r
complete -c moi -n "__fish_moi_using_subcommand archive; and __fish_seen_subcommand_from clean" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand archive; and __fish_seen_subcommand_from clean" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand archive; and __fish_seen_subcommand_from clean" -l dry-run -d 'Show what would go, and remove nothing'
complete -c moi -n "__fish_moi_using_subcommand archive; and __fish_seen_subcommand_from clean" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand archive; and __fish_seen_subcommand_from clean" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand archive; and __fish_seen_subcommand_from clean" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand archive; and __fish_seen_subcommand_from clean" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand archive; and __fish_seen_subcommand_from help" -f -a "clean" -d 'Remove what it holds for good, once you type delete'
complete -c moi -n "__fish_moi_using_subcommand archive; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand undo" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand undo" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand undo" -l yes -d 'Do it without asking (without a terminal, nothing is undone unless this is given)'
complete -c moi -n "__fish_moi_using_subcommand undo" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand undo" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand undo" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand undo" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand diff" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand diff" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand diff" -l show-secrets -d 'Show secret values instead of masking them (root only)'
complete -c moi -n "__fish_moi_using_subcommand diff" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand diff" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand diff" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand diff" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand context; and not __fish_seen_subcommand_from share help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand context; and not __fish_seen_subcommand_from share help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand context; and not __fish_seen_subcommand_from share help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand context; and not __fish_seen_subcommand_from share help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand context; and not __fish_seen_subcommand_from share help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand context; and not __fish_seen_subcommand_from share help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand context; and not __fish_seen_subcommand_from share help" -f -a "share" -d 'Upload CONTEXT.md to the private share bucket and print an expiring link (the first time, asks for the bucket and sets it up)'
complete -c moi -n "__fish_moi_using_subcommand context; and not __fish_seen_subcommand_from share help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from share" -l ttl -d 'Link lifetime such as 30m or 2h (default from config, capped at context.share.max_ttl)' -r
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from share" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from share" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from share" -l revoke -d 'Delete every shared copy now (links stop working immediately)'
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from share" -l list -d 'List active shares and their expiry'
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from share" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from share" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from share" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from share" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from help" -f -a "share" -d 'Upload CONTEXT.md to the private share bucket and print an expiring link (the first time, asks for the bucket and sets it up)'
complete -c moi -n "__fish_moi_using_subcommand context; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand notes" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand notes" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand notes" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand notes" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand notes" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand notes" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand audit" -l forget -d 'Take a path in /etc (and what is under it) out of the backup again' -r
complete -c moi -n "__fish_moi_using_subcommand audit" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand audit" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand audit" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand audit" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand audit" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand audit" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand clean" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand clean" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand clean" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand clean" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand clean" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand clean" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand keep" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand keep" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand keep" -l list -d 'What you kept'
complete -c moi -n "__fish_moi_using_subcommand keep" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand keep" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand keep" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand keep" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand data; and not __fish_seen_subcommand_from fungible keep forget help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand data; and not __fish_seen_subcommand_from fungible keep forget help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand data; and not __fish_seen_subcommand_from fungible keep forget help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand data; and not __fish_seen_subcommand_from fungible keep forget help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand data; and not __fish_seen_subcommand_from fungible keep forget help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand data; and not __fish_seen_subcommand_from fungible keep forget help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand data; and not __fish_seen_subcommand_from fungible keep forget help" -f -a "fungible" -d 'Declare a path data that can be had again: never backed up, never a gap, never cleaned up'
complete -c moi -n "__fish_moi_using_subcommand data; and not __fish_seen_subcommand_from fungible keep forget help" -f -a "keep" -d 'Keep a path in the backup, from the next one on'
complete -c moi -n "__fish_moi_using_subcommand data; and not __fish_seen_subcommand_from fungible keep forget help" -f -a "forget" -d 'Take a path out of the backup, or out of the data that can be had again'
complete -c moi -n "__fish_moi_using_subcommand data; and not __fish_seen_subcommand_from fungible keep forget help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from fungible" -l why -d 'Why it can be had again, shown wherever the path is' -r
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from fungible" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from fungible" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from fungible" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from fungible" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from fungible" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from fungible" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from keep" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from keep" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from keep" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from keep" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from keep" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from keep" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from forget" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from forget" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from forget" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from forget" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from forget" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from forget" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from help" -f -a "fungible" -d 'Declare a path data that can be had again: never backed up, never a gap, never cleaned up'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from help" -f -a "keep" -d 'Keep a path in the backup, from the next one on'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from help" -f -a "forget" -d 'Take a path out of the backup, or out of the data that can be had again'
complete -c moi -n "__fish_moi_using_subcommand data; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand check" -l ack -d 'storage only: make the disks\' current SMART counters their new baseline and acknowledge a failed self-test (every disk, or the one named by device or serial number)' -r
complete -c moi -n "__fish_moi_using_subcommand check" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand check" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand check" -l push -d 'Push results to Uptime Kuma (manual runs never push otherwise)'
complete -c moi -n "__fish_moi_using_subcommand check" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand check" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand check" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand check" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -f -a "sync" -d 'Make moi\'s monitors, put them right and clean them up; ask about monitors in their way'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -f -a "list" -d 'List monitors and whose each is'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -f -a "test" -d 'Send a test through every place moi\'s alerts go'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -f -a "manual" -d 'Take over a monitor of moi\'s: moi stops changing it'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -f -a "managed" -d 'Give a monitor you took over, or kept, back to moi'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -f -a "rename" -d 'Give one of moi\'s monitors your own name, in place (its history stays); moi keeps it'
complete -c moi -n "__fish_moi_using_subcommand monitors; and not __fish_seen_subcommand_from sync list test manual managed rename help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from sync" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from sync" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from sync" -l dry-run -d 'Print what a sync would do and ask, without logging in (reads kuma.db)'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from sync" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from sync" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from sync" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from sync" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from list" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from list" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from list" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from list" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from list" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from test" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from test" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from test" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from test" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from test" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from test" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from manual" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from manual" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from manual" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from manual" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from manual" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from manual" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from managed" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from managed" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from managed" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from managed" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from managed" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from managed" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from rename" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from rename" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from rename" -l default -d 'Give it moi\'s own name again'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from rename" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from rename" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from rename" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from rename" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from help" -f -a "sync" -d 'Make moi\'s monitors, put them right and clean them up; ask about monitors in their way'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from help" -f -a "list" -d 'List monitors and whose each is'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from help" -f -a "test" -d 'Send a test through every place moi\'s alerts go'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from help" -f -a "manual" -d 'Take over a monitor of moi\'s: moi stops changing it'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from help" -f -a "managed" -d 'Give a monitor you took over, or kept, back to moi'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from help" -f -a "rename" -d 'Give one of moi\'s monitors your own name, in place (its history stays); moi keeps it'
complete -c moi -n "__fish_moi_using_subcommand monitors; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand backup" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand backup" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand backup" -l dry-run -d 'Show what would be backed up (paths, dumps, sizes, why) and run every guard, without writing'
complete -c moi -n "__fish_moi_using_subcommand backup" -l drill -d 'Restore-test the latest backup into throwaway containers'
complete -c moi -n "__fish_moi_using_subcommand backup" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand backup" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand backup" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand backup" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -f -a "watch" -d 'Keep these containers up to date'
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -f -a "unwatch" -d 'Update these no more'
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -f -a "now" -d 'Look and update now, as each night'
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -f -a "bump" -d 'Take a newer release that moi does not take by itself: one your compose file pins, a new major version. Asks first'
complete -c moi -n "__fish_moi_using_subcommand updates; and not __fish_seen_subcommand_from watch unwatch now bump help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from watch" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from watch" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from watch" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from watch" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from watch" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from watch" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from unwatch" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from unwatch" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from unwatch" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from unwatch" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from unwatch" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from unwatch" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from now" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from now" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from now" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from now" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from now" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from now" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from bump" -l to -d 'The tag to go to; default: the newest release' -r
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from bump" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from bump" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from bump" -l yes -d 'Ask nothing: update it'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from bump" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from bump" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from bump" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from bump" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from help" -f -a "watch" -d 'Keep these containers up to date'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from help" -f -a "unwatch" -d 'Update these no more'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from help" -f -a "now" -d 'Look and update now, as each night'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from help" -f -a "bump" -d 'Take a newer release that moi does not take by itself: one your compose file pins, a new major version. Asks first'
complete -c moi -n "__fish_moi_using_subcommand updates; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand push" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand push" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand push" -l force -d 'Push even if nothing changed'
complete -c moi -n "__fish_moi_using_subcommand push" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand push" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand push" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand push" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand pull" -l repository -d 'restic repository URL (default: from config)' -r
complete -c moi -n "__fish_moi_using_subcommand pull" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand pull" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand pull" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand pull" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand pull" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand pull" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand restore" -l bundle -d 'Extracted bundle directory (from `moi pull`)' -r -F
complete -c moi -n "__fish_moi_using_subcommand restore" -l only -d 'Only these phases (comma separated)' -r
complete -c moi -n "__fish_moi_using_subcommand restore" -l from -d 'Start at this phase' -r
complete -c moi -n "__fish_moi_using_subcommand restore" -l skip -d 'Skip these phases (comma separated)' -r
complete -c moi -n "__fish_moi_using_subcommand restore" -l snapshot -d 'Restore the data from this restic snapshot instead of the latest one' -r
complete -c moi -n "__fish_moi_using_subcommand restore" -l undo -d 'Put back what this phase replaced, from its .pre-moi copies, and undo what else it did' -r
complete -c moi -n "__fish_moi_using_subcommand restore" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand restore" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand restore" -l dry-run -d 'Print every action without changing anything'
complete -c moi -n "__fish_moi_using_subcommand restore" -l yes -d 'Don\'t ask before each phase (never skips disk-format or firewall confirmations)'
complete -c moi -n "__fish_moi_using_subcommand restore" -l list -d 'List the phases'
complete -c moi -n "__fish_moi_using_subcommand restore" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand restore" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand restore" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand restore" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand verify" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand verify" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand verify" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand verify" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand verify" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand verify" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand boot; and not __fish_seen_subcommand_from remove add help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand boot; and not __fish_seen_subcommand_from remove add help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand boot; and not __fish_seen_subcommand_from remove add help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand boot; and not __fish_seen_subcommand_from remove add help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand boot; and not __fish_seen_subcommand_from remove add help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand boot; and not __fish_seen_subcommand_from remove add help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand boot; and not __fish_seen_subcommand_from remove add help" -f -a "remove" -d 'Take a stack off what moi brings up after a boot'
complete -c moi -n "__fish_moi_using_subcommand boot; and not __fish_seen_subcommand_from remove add help" -f -a "add" -d 'Put a stack back on what moi brings up after a boot'
complete -c moi -n "__fish_moi_using_subcommand boot; and not __fish_seen_subcommand_from remove add help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from remove" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from remove" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from remove" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from remove" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from remove" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from remove" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from add" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from add" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from add" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from add" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from add" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from add" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from help" -f -a "remove" -d 'Take a stack off what moi brings up after a boot'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from help" -f -a "add" -d 'Put a stack back on what moi brings up after a boot'
complete -c moi -n "__fish_moi_using_subcommand boot; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand recovery-card" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand recovery-card" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand recovery-card" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand recovery-card" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand recovery-card" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand recovery-card" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -f -a "apply" -d 'Apply the managed chains (auto-rollback when run over SSH)'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -f -a "diff" -d 'Show the difference between live and configured rules'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -f -a "restore" -d 'Put back the rules a `moi firewall apply` replaced (the saving its change in `moi log` names)'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -f -a "status" -d 'Show which firewall is in charge, what moi opened in it, and the state of moi\'s own chains'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -f -a "open" -d 'Let a port in, in the firewall that is in charge (firewalld, ufw or moi\'s rules file)'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -f -a "close" -d 'Stop letting in a port that `moi firewall open` opened; no other port is ever closed'
complete -c moi -n "__fish_moi_using_subcommand firewall; and not __fish_seen_subcommand_from apply diff restore status open close help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from apply" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from apply" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from apply" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from apply" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from apply" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from apply" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from diff" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from diff" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from diff" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from diff" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from diff" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from diff" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from restore" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from restore" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from restore" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from restore" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from restore" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from restore" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from status" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from status" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from status" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from status" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from status" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from open" -l from -d 'Only from this network (CIDR), instead of from anywhere' -r
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from open" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from open" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from open" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from open" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from open" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from open" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from close" -l from -d 'The network it was opened for' -r
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from close" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from close" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from close" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from close" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from close" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from close" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from help" -f -a "apply" -d 'Apply the managed chains (auto-rollback when run over SSH)'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from help" -f -a "diff" -d 'Show the difference between live and configured rules'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from help" -f -a "restore" -d 'Put back the rules a `moi firewall apply` replaced (the saving its change in `moi log` names)'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from help" -f -a "status" -d 'Show which firewall is in charge, what moi opened in it, and the state of moi\'s own chains'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from help" -f -a "open" -d 'Let a port in, in the firewall that is in charge (firewalld, ufw or moi\'s rules file)'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from help" -f -a "close" -d 'Stop letting in a port that `moi firewall open` opened; no other port is ever closed'
complete -c moi -n "__fish_moi_using_subcommand firewall; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand config; and not __fish_seen_subcommand_from check path help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand config; and not __fish_seen_subcommand_from check path help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand config; and not __fish_seen_subcommand_from check path help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand config; and not __fish_seen_subcommand_from check path help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand config; and not __fish_seen_subcommand_from check path help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand config; and not __fish_seen_subcommand_from check path help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand config; and not __fish_seen_subcommand_from check path help" -f -a "check" -d 'Validate config and secrets, print the effective config (secrets masked)'
complete -c moi -n "__fish_moi_using_subcommand config; and not __fish_seen_subcommand_from check path help" -f -a "path" -d 'Print the path of the config and secrets files'
complete -c moi -n "__fish_moi_using_subcommand config; and not __fish_seen_subcommand_from check path help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from check" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from check" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from check" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from check" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from check" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from check" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from path" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from path" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from path" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from path" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from path" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from path" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "check" -d 'Validate config and secrets, print the effective config (secrets masked)'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "path" -d 'Print the path of the config and secrets files'
complete -c moi -n "__fish_moi_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand secret; and not __fish_seen_subcommand_from set list unset help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand secret; and not __fish_seen_subcommand_from set list unset help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand secret; and not __fish_seen_subcommand_from set list unset help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand secret; and not __fish_seen_subcommand_from set list unset help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand secret; and not __fish_seen_subcommand_from set list unset help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand secret; and not __fish_seen_subcommand_from set list unset help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand secret; and not __fish_seen_subcommand_from set list unset help" -f -a "set" -d 'Store a secret: asked for without echo, or from --stdin or --from-file'
complete -c moi -n "__fish_moi_using_subcommand secret; and not __fish_seen_subcommand_from set list unset help" -f -a "list" -d 'List the secrets and the settings that use them (never their values)'
complete -c moi -n "__fish_moi_using_subcommand secret; and not __fish_seen_subcommand_from set list unset help" -f -a "unset" -d 'Remove a secret'
complete -c moi -n "__fish_moi_using_subcommand secret; and not __fish_seen_subcommand_from set list unset help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from set" -l from-file -d 'Read the value from a file (a trailing newline is dropped)' -r -F
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from set" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from set" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from set" -l stdin -d 'Read the value from one line of standard input'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from set" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from set" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from set" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from set" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from list" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from list" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from list" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from list" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from list" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from unset" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from unset" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from unset" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from unset" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from unset" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from unset" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from help" -f -a "set" -d 'Store a secret: asked for without echo, or from --stdin or --from-file'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from help" -f -a "list" -d 'List the secrets and the settings that use them (never their values)'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from help" -f -a "unset" -d 'Remove a secret'
complete -c moi -n "__fish_moi_using_subcommand secret; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand status" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand status" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand status" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand status" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand status" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand status" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand doctor" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand doctor" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand doctor" -l fix -d 'Fix what loses nothing and needs no decision at once (what a part in use lacks, moi\'s service, SELinux labels on moi\'s files), and ask before the rest'
complete -c moi -n "__fish_moi_using_subcommand doctor" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand doctor" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand doctor" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand doctor" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand daemon" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand daemon" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand daemon" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand daemon" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand daemon" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand daemon" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand uninstall" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand uninstall" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand uninstall" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand uninstall" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand uninstall" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand uninstall" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -f -a "up" -d 'Make this server\'s tunnel, the sign-in in front of the name, its rule and record (idempotent)'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -f -a "status" -d 'Connector, rule, record, the look from outside, keys'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -f -a "connect" -d 'Print the one command to run on a computer'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -f -a "authorize" -d 'Allow a computer\'s key to log in'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -f -a "confirm" -d 'Keep a change made over the tunnel'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -f -a "down" -d 'Remove what `up` made, at Cloudflare and here; nothing is put back'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -f -a "session" -d 'Used by sshd for the terminal in the browser: its lasting session, on this terminal'
complete -c moi -n "__fish_moi_using_subcommand ssh; and not __fish_seen_subcommand_from up status connect authorize confirm down session help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l hostname -d 'The public host name that answers SSH (default: `[ssh] hostname`, else `ssh.<your domain>`)' -r
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l user -d 'Who logs in over SSH (default: `[ssh] user`, else who ran it through sudo)' -r
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l inner -d 'Used by moi itself: apply the way in into this record (the unit behind the rollback timer)' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l dry-run -d 'Print the plan without changing anything'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l yes -d 'Don\'t ask before applying the plan'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l browser -d 'The sign-in in front of the name opens a terminal in the browser too (the default)'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l no-browser -d 'No terminal in the browser: only `ssh` from a computer'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l lasting-session -d 'The terminal in the browser comes back to its session after a refresh or a closed tab (the default)'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l no-lasting-session -d 'Each opening of the terminal in the browser is a new session'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l keys-only -d 'Password logins off once a key can log in (the default)'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l passwords -d 'Password logins stay as they are'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from up" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from status" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from status" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from status" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from status" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from status" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from connect" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from connect" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from connect" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from connect" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from connect" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from connect" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from authorize" -l name -d 'A name for the key (its comment)' -r
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from authorize" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from authorize" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from authorize" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from authorize" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from authorize" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from authorize" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from confirm" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from confirm" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from confirm" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from confirm" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from confirm" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from confirm" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from down" -l rollback -d 'Used by moi itself: undo this record (the rollback timer)' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from down" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from down" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from down" -l dry-run -d 'Print what would be removed without changing anything'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from down" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from down" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from down" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from down" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from session" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from session" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from session" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from session" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from session" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from session" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from help" -f -a "up" -d 'Make this server\'s tunnel, the sign-in in front of the name, its rule and record (idempotent)'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from help" -f -a "status" -d 'Connector, rule, record, the look from outside, keys'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from help" -f -a "connect" -d 'Print the one command to run on a computer'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from help" -f -a "authorize" -d 'Allow a computer\'s key to log in'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from help" -f -a "confirm" -d 'Keep a change made over the tunnel'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from help" -f -a "down" -d 'Remove what `up` made, at Cloudflare and here; nothing is put back'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from help" -f -a "session" -d 'Used by sshd for the terminal in the browser: its lasting session, on this terminal'
complete -c moi -n "__fish_moi_using_subcommand ssh; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and not __fish_seen_subcommand_from status r2 help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and not __fish_seen_subcommand_from status r2 help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and not __fish_seen_subcommand_from status r2 help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and not __fish_seen_subcommand_from status r2 help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and not __fish_seen_subcommand_from status r2 help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and not __fish_seen_subcommand_from status r2 help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and not __fish_seen_subcommand_from status r2 help" -f -a "status" -d 'Every piece moi has there, what is wrong with it, and what the API token lacks'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and not __fish_seen_subcommand_from status r2 help" -f -a "r2" -d 'Make moi\'s own R2 buckets, for the backups and for `moi context share`, and guard the free limits'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and not __fish_seen_subcommand_from status r2 help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from status" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from status" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from status" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from status" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from status" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -l backup-bucket -d 'The name of the backups\' bucket (default: moi-<server>-backup)' -r
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -l context-bucket -d 'The name of the bucket for context shares (default: moi-<server>-context)' -r
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -l keys-from -d 'A file with the buckets\' Access Key ID on its first line and the Secret Access Key on its second' -r -F
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -l backup -d 'Back up off this server to R2 (without it, asked at a terminal)'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -l context -d 'Share context through R2 (without it, asked at a terminal)'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -l yes -d 'Ask nothing: what has no flag is a no, and a bucket moi did not make is kept'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from r2" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from help" -f -a "status" -d 'Every piece moi has there, what is wrong with it, and what the API token lacks'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from help" -f -a "r2" -d 'Make moi\'s own R2 buckets, for the backups and for `moi context share`, and guard the free limits'
complete -c moi -n "__fish_moi_using_subcommand cloudflare; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -f -a "add" -d 'Give an app a name on the internet under your domain at Cloudflare (photos.example.com): a DNS record and this server\'s tunnel at Cloudflare, a sign-in in front of it if only you may open it, the route in your reverse proxy, and a monitor. Shows the plan and asks before anything changes; what a flag leaves out is asked at a terminal'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -f -a "list" -d 'Every name, at home and public, and why a container has none'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -f -a "edit" -d 'Change a name: a public one\'s name, port, sign-in or paths; a name at home\'s first part or port, switched off or on, shown on Homepage or not'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -f -a "remove" -d 'Take a public name away at once: its route in the proxy first (nothing reaches the app through it from then on), then its DNS record and sign-in at Cloudflare, and its monitor'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -f -a "test" -d 'Follow a name from the internet (or the home network) to its container, step by step, and say where it stops; changes nothing'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -f -a "proxy" -d 'moi\'s own reverse proxy, for a server that has none: Traefik, on ports 80 and 443'
complete -c moi -n "__fish_moi_using_subcommand route; and not __fish_seen_subcommand_from add list edit remove test proxy help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l name -d 'Its public name: a word (`photos` becomes photos.<your domain>) or the whole name; default: the app\'s usual name' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l port -d 'The port of the app\'s web page inside its container, when moi found none or another; default: the port where moi found a web page' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l who -d 'Who may open it. `me`: only you; Cloudflare asks for a sign-in (a code e-mailed to you) before anyone reaches the app. `anyone`: everybody on the internet; only the app\'s own login protects it. Default: me' -r -f -a "me\t'Only you, after the sign-in of Cloudflare Access'
anyone\t'Everybody: nothing stands in front of the app but itself'"
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l email -d 'With `--who me`: your e-mail address, the only one the sign-in lets in; Cloudflare sends the codes there. Asked once, then remembered' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l health -d 'The path Uptime Kuma\'s monitor opens to see whether the app is well (like /health); with `--who me` it is open to everybody so that the monitor reaches it. `none` for none; default: the app\'s known one' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l public -d 'With `--who me`: paths that phone apps or other servers must reach without the sign-in (like /api/), commas or spaces between; each, and everything below it, is open to everybody. `none` for none; default: what the app is known to need' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l block -d 'Paths the proxy refuses through this public name, however they are spelled (like /admin); at home they still work. Commas or spaces between, `none` for none' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l only -d 'The only paths this public name lets through; every other is refused. `/` alone is the first page and nothing below it. Commas or spaces between, `none` for every path' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l keyword -d 'A word the page at the health path must hold for the monitor to say the app is well' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l at-home -d 'How the public name is reached from your home network. `direct`: AdGuard Home answers it with this server\'s own address, and the proxy gets a certificate from Let\'s Encrypt for it, so nothing goes through Cloudflare at home. `cloudflare`: through Cloudflare, as from anywhere' -r -f -a "direct\t''
cloudflare\t''"
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l health-key -d 'Whether the monitor sends the key the app publishes to every browser (an anon or publishable key), read from the app each time and never kept by moi. `publishable`: it does, at the app\'s health path for that key; `none`: it sends no key. A secret key is never sent' -r -f -a "publishable\t''
none\t''"
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l video -d 'For an app that serves video (a media server), which Cloudflare\'s terms do not let through its network on the free plan: `public` makes the name all the same, `home` keeps the app at home only. Default: home' -r -f -a "public\t'A public name all the same'
home\t'No public name: the app stays on the LAN'"
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l domain -d 'Your domain at Cloudflare (example.com) for this name, when moi does not know it yet (`moi init domain` sets it for good)' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l yes -d 'Ask nothing: what no flag says takes its default, and the plan is made without asking. It never answers whether something moi did not make (a route, a record, a sign-in) is replaced: then nothing is made'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from add" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from list" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from list" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from list" -l all -d 'Also the containers on whose ports no web page was found'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from list" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from list" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from list" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l name -d 'Its public name: a word (`photos` becomes photos.<your domain>) or the whole name; default: the app\'s usual name' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l port -d 'The port of the app\'s web page inside its container, when moi found none or another; default: the port where moi found a web page' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l who -d 'Who may open it. `me`: only you; Cloudflare asks for a sign-in (a code e-mailed to you) before anyone reaches the app. `anyone`: everybody on the internet; only the app\'s own login protects it. Default: me' -r -f -a "me\t'Only you, after the sign-in of Cloudflare Access'
anyone\t'Everybody: nothing stands in front of the app but itself'"
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l email -d 'With `--who me`: your e-mail address, the only one the sign-in lets in; Cloudflare sends the codes there. Asked once, then remembered' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l health -d 'The path Uptime Kuma\'s monitor opens to see whether the app is well (like /health); with `--who me` it is open to everybody so that the monitor reaches it. `none` for none; default: the app\'s known one' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l public -d 'With `--who me`: paths that phone apps or other servers must reach without the sign-in (like /api/), commas or spaces between; each, and everything below it, is open to everybody. `none` for none; default: what the app is known to need' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l block -d 'Paths the proxy refuses through this public name, however they are spelled (like /admin); at home they still work. Commas or spaces between, `none` for none' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l only -d 'The only paths this public name lets through; every other is refused. `/` alone is the first page and nothing below it. Commas or spaces between, `none` for every path' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l keyword -d 'A word the page at the health path must hold for the monitor to say the app is well' -r
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l at-home -d 'How the public name is reached from your home network. `direct`: AdGuard Home answers it with this server\'s own address, and the proxy gets a certificate from Let\'s Encrypt for it, so nothing goes through Cloudflare at home. `cloudflare`: through Cloudflare, as from anywhere' -r -f -a "direct\t''
cloudflare\t''"
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l health-key -d 'Whether the monitor sends the key the app publishes to every browser (an anon or publishable key), read from the app each time and never kept by moi. `publishable`: it does, at the app\'s health path for that key; `none`: it sends no key. A secret key is never sent' -r -f -a "publishable\t''
none\t''"
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l homepage -d 'A name at home: whether Homepage shows a card for it. `no`: its card goes and moi makes none again; `yes`: moi makes it again' -r -f -a "yes\t''
no\t''"
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l yes -d 'Ask nothing: what no flag says takes its default, and the plan is made without asking. It never answers whether something moi did not make (a route, a record, a sign-in) is replaced: then nothing is made'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l on -d 'A name at home: answer it again (after `--off`)'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l off -d 'A name at home: stop answering it; its route goes from the proxy, and the daemon does not make it again until `--on`'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from edit" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from remove" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from remove" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from remove" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from remove" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from remove" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from remove" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from test" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from test" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from test" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from test" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from test" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from test" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from proxy" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from proxy" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from proxy" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from proxy" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from proxy" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from proxy" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from proxy" -f -a "install" -d 'Install Traefik as this server\'s reverse proxy, where none runs and nothing else has ports 80 and 443, and write every name into it'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from proxy" -f -a "remove" -d 'Take the Traefik moi installed away. moi remembers every name and writes it into the next reverse proxy that runs here, moi\'s own or another\'s'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from proxy" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from help" -f -a "add" -d 'Give an app a name on the internet under your domain at Cloudflare (photos.example.com): a DNS record and this server\'s tunnel at Cloudflare, a sign-in in front of it if only you may open it, the route in your reverse proxy, and a monitor. Shows the plan and asks before anything changes; what a flag leaves out is asked at a terminal'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from help" -f -a "list" -d 'Every name, at home and public, and why a container has none'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from help" -f -a "edit" -d 'Change a name: a public one\'s name, port, sign-in or paths; a name at home\'s first part or port, switched off or on, shown on Homepage or not'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from help" -f -a "remove" -d 'Take a public name away at once: its route in the proxy first (nothing reaches the app through it from then on), then its DNS record and sign-in at Cloudflare, and its monitor'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from help" -f -a "test" -d 'Follow a name from the internet (or the home network) to its container, step by step, and say where it stops; changes nothing'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from help" -f -a "proxy" -d 'moi\'s own reverse proxy, for a server that has none: Traefik, on ports 80 and 443'
complete -c moi -n "__fish_moi_using_subcommand route; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand certificate; and not __fish_seen_subcommand_from status renew dns help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand certificate; and not __fish_seen_subcommand_from status renew dns help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand certificate; and not __fish_seen_subcommand_from status renew dns help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand certificate; and not __fish_seen_subcommand_from status renew dns help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand certificate; and not __fish_seen_subcommand_from status renew dns help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand certificate; and not __fish_seen_subcommand_from status renew dns help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand certificate; and not __fish_seen_subcommand_from status renew dns help" -f -a "status" -d 'The names it is for, until when it holds, and why the last try failed'
complete -c moi -n "__fish_moi_using_subcommand certificate; and not __fish_seen_subcommand_from status renew dns help" -f -a "renew" -d 'Ask Let\'s Encrypt for it now, whatever its dates say'
complete -c moi -n "__fish_moi_using_subcommand certificate; and not __fish_seen_subcommand_from status renew dns help" -f -a "dns" -d 'What the ACME client calls for the proof in DNS'
complete -c moi -n "__fish_moi_using_subcommand certificate; and not __fish_seen_subcommand_from status renew dns help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from status" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from status" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from status" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from status" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from status" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from renew" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from renew" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from renew" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from renew" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from renew" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from renew" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from dns" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from dns" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from dns" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from dns" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from dns" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from dns" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from help" -f -a "status" -d 'The names it is for, until when it holds, and why the last try failed'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from help" -f -a "renew" -d 'Ask Let\'s Encrypt for it now, whatever its dates say'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from help" -f -a "dns" -d 'What the ACME client calls for the proof in DNS'
complete -c moi -n "__fish_moi_using_subcommand certificate; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "up" -d 'Set up or rebuild everything on this server'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "down" -d 'Remove what `devbox up` set up on this server; the devbox\'s VM stays unless you ask for it to go'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "update" -d 'Install the newest release of devbox, set it up, and go back if that fails'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "status" -d 'Show the devbox, gateway, routing and health on one screen'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "sleep" -d 'Put the devbox to sleep now, its memory saved; it wakes when you open the editor or a terminal'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "doctor" -d 'Run every check and print the fix for each failure'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "pair" -d 'Let a phone or a computer in: to the devbox, to this server\'s shell, or both'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "ssh" -d 'The keys that may log in over SSH, and how SSH stands: SSH to the devbox (this server itself: `moi ssh`)'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "ntfy" -d 'Where pushes to your phone go: how to subscribe, a test push, a new topic'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "archive" -d 'What devbox kept before it removed or replaced something, and emptying it'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "log" -d 'Show every change devbox made here, with what made it and why'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "password" -d 'Rotate the password that wakes the devbox'
complete -c moi -n "__fish_moi_using_subcommand devbox; and not __fish_seen_subcommand_from up down update status sleep doctor pair ssh ntfy archive log password help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l domain -d 'The domain: the editor is at code.<domain>, SSH at devbox.<domain>' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l code-host -d 'The editor\'s host, when it is not code.<domain>' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l ssh-host -d 'The SSH host, when it is not devbox.<domain>' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l instance -d 'The Incus instance [default: devbox]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l cpu -d 'The devbox\'s vCPUs, of a new one or the one that is there [default: 3]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l memory -d 'The devbox\'s memory, of a new one or the one that is there [default: 5GiB]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l disk -d 'The devbox\'s disk, of a new one or the one that is there: a size, never smaller than it is, or auto, with which this server\'s disk is 85% full when the devbox\'s is [default: 60GiB]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l image -d 'Image of a new devbox\'s VM [default: images:ubuntu/26.04/cloud]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l user -d 'The user in the devbox [default: the user who ran sudo]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l dotfiles -d 'Your dotfiles repository, cloned into the devbox and applied' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l idle -d 'Idle time before the devbox sleeps [default: 5m]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l no-agents -d 'Agents not to install (claude, codex, opencode; `none` installs all three again)' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l traefik-network -d 'The Docker network Traefik is on [default: the bridge network found on its container]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l kuma-updates-url -d 'An Uptime Kuma push monitor\'s URL, which every update reports to [default: moi\'s "Devbox Updates" monitor]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l ntfy-url -d 'The ntfy server pushes to your phone go through [default: ntfy.sh]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l ntfy-topic -d 'The ntfy topic [default: a new unguessable one]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l ntfy-token-file -d 'A file with an access token for the ntfy server, when it wants one' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l github-token-from -d 'Give the devbox this server\'s GitHub token: from gh, or from the environment' -r -f -a "gh\t''
env\t''"
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l ssh-keys -d 'SSH public keys for a new devbox\'s user [default: the keys you log in with]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l wake-password-file -d 'A file with the password that wakes the devbox' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l binaries -d 'A directory with devbox built for the devbox, instead of a release' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l release -d 'The release to install, on this server when it has none and in the devbox [default: the newest final release]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l metrics-key -d 'Install the metrics agent (Beszel\'s) in the devbox for a hub: the hub\'s public key, one `ssh-ed25519 …` line' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l ssh-port -d 'The port the gateway\'s SSH server listens on [default: 2222]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l http-port -d 'The port the gateway\'s HTTP listener takes [default: 8080]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l cleanup -d 'Remove what closed terminals in the devbox left, automatically [default: as it is; on for a new devbox]' -r -f -a "on\t''
off\t''"
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l host-shell-key -d 'A public key that may reach this server\'s shell (repeat for more); a list apart from the devbox\'s keys' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l host-user -d 'Your own user on this server, whom the server\'s own shell logs in as [default: the one it was, else the user who ran sudo]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l now -d 'Restart the devbox now for another size, instead of giving it at its next sleep'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l keep-asleep -d 'Leave a sleeping devbox asleep when all it lacks is this server\'s new release; the gateway brings that in when it next wakes (what `devbox update` runs)'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l no-install -d 'Stop when devbox is not installed on this server, instead of installing a release'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l no-metrics -d 'Remove the metrics agent from the devbox'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l host-shell -d 'Let the Rex app and `ssh host@<SSH host>` into this server\'s own shell, through the gateway, as your user here [default: as it is; off at first]'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l no-host-shell -d 'Turn the server\'s own shell off: the gateway\'s key leaves your `authorized_keys`'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l router-port -d 'Open port 22 on the router through UPnP, where the router offers it, without asking'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l no-router-port -d 'Never open the router\'s port: forwarding it stays with you'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l dry-run -d 'Show what would change and change nothing'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l yes -d 'Do not ask before applying (never supplies a password)'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from up" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from down" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from down" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from down" -l dry-run -d 'Show what would be removed and change nothing'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from down" -l yes -d 'Do not ask: remove it, and keep the devbox\'s VM'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from down" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from down" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from down" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from down" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from update" -l release -d 'Install this release (a tag such as v1.3.0) instead of the newest, or go back to it' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from update" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from update" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from update" -l dry-run -d 'Show what would be done and change nothing'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from update" -l yes -d 'Do not ask before updating'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from update" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from update" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from update" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from update" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from status" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from status" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from status" -l why -d 'Show instead what the gateway decided about sleep and waking in the last 24 hours, with the reason for each'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from status" -l all -d 'With --why: every decision of the last 24 hours, not only the latest'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from status" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from status" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from status" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from sleep" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from sleep" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from sleep" -l yes -d 'Do not ask when an agent is at work or a program runs: sleep anyway'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from sleep" -l if-idle -d 'Sleep only when nothing would stop an idle sleep'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from sleep" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from sleep" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from sleep" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from sleep" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from doctor" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from doctor" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from doctor" -l fix -d 'Then fix what devbox can: at once what loses nothing and needs no decision, and the rest after a question each; then check again'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from doctor" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from doctor" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from doctor" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from doctor" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from pair" -l to -d 'What the device may reach: devbox, server or both [asked]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from pair" -l device -d 'Which kind of device: phone (or tablet) or computer [asked]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from pair" -l name -d 'The name its key gets [default: phone or computer]' -r
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from pair" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from pair" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from pair" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from pair" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from pair" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from pair" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -f -a "keys" -d 'List the keys that are let in, add one or remove one'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -f -a "connect" -d 'Print one block to paste on a computer: it pins the gateway\'s host key and writes `Host <name>` into ~/.ssh/config'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -f -a "status" -d 'The SSH host, the gateway\'s host key and whether the devbox lets the gateway in'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -f -a "unban" -d 'Lift the gateway\'s SSH ban of an address (`moi devbox status` lists the banned ones)'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ssh" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ntfy" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ntfy" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ntfy" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ntfy" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ntfy" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ntfy" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ntfy" -f -a "show" -d 'How to subscribe your phone'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ntfy" -f -a "test" -d 'Send a test push'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ntfy" -f -a "rotate" -d 'Make a new topic, for when the old one got out'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from ntfy" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from archive" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from archive" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from archive" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from archive" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from archive" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from archive" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from archive" -f -a "clean" -d 'Remove what it holds for good, once you type delete'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from archive" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from log" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from log" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from log" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from log" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from log" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from log" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from password" -l password-file -d 'A file with the new password, instead of being asked for it' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from password" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from password" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from password" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from password" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from password" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from password" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "up" -d 'Set up or rebuild everything on this server'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "down" -d 'Remove what `devbox up` set up on this server; the devbox\'s VM stays unless you ask for it to go'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "update" -d 'Install the newest release of devbox, set it up, and go back if that fails'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "status" -d 'Show the devbox, gateway, routing and health on one screen'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "sleep" -d 'Put the devbox to sleep now, its memory saved; it wakes when you open the editor or a terminal'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "doctor" -d 'Run every check and print the fix for each failure'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "pair" -d 'Let a phone or a computer in: to the devbox, to this server\'s shell, or both'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "ssh" -d 'The keys that may log in over SSH, and how SSH stands: SSH to the devbox (this server itself: `moi ssh`)'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "ntfy" -d 'Where pushes to your phone go: how to subscribe, a test push, a new topic'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "archive" -d 'What devbox kept before it removed or replaced something, and emptying it'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "log" -d 'Show every change devbox made here, with what made it and why'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "password" -d 'Rotate the password that wakes the devbox'
complete -c moi -n "__fish_moi_using_subcommand devbox; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -f -a "commands" -d 'Every command and what it is to a session: read, write, waits for you, or not offered'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -f -a "grants" -d 'Who holds which grant, and the windows open'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -f -a "revoke" -d 'End a grant: its next call is refused, a running exec command stopped'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -f -a "passkey" -d 'A one-time link that makes a passkey for moi\'s pages, for when every device is lost'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -f -a "pin" -d 'Set or change the moi PIN, for devices where no passkey works'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -f -a "serve" -d 'moi-mcp: the connector\'s front door, as moi-mcp.service runs it'
complete -c moi -n "__fish_moi_using_subcommand mcp; and not __fish_seen_subcommand_from commands grants revoke passkey pin serve help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from commands" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from commands" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from commands" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from commands" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from commands" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from commands" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from grants" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from grants" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from grants" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from grants" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from grants" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from grants" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from revoke" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from revoke" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from revoke" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from revoke" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from revoke" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from revoke" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from passkey" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from passkey" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from passkey" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from passkey" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from passkey" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from passkey" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from pin" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from pin" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from pin" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from pin" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from pin" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from pin" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from serve" -l listen -d 'Where to listen: only an address of this machine' -r
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from serve" -l here -d 'Answer here rather than through the daemon, served from this origin (a fixture server)' -r
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from serve" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from serve" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from serve" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from serve" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from serve" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from serve" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from help" -f -a "commands" -d 'Every command and what it is to a session: read, write, waits for you, or not offered'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from help" -f -a "grants" -d 'Who holds which grant, and the windows open'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from help" -f -a "revoke" -d 'End a grant: its next call is refused, a running exec command stopped'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from help" -f -a "passkey" -d 'A one-time link that makes a passkey for moi\'s pages, for when every device is lost'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from help" -f -a "pin" -d 'Set or change the moi PIN, for devices where no passkey works'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from help" -f -a "serve" -d 'moi-mcp: the connector\'s front door, as moi-mcp.service runs it'
complete -c moi -n "__fish_moi_using_subcommand mcp; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand completions" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand completions" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand completions" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand completions" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand completions" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand completions" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand screen" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand screen" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand screen" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand screen" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand screen" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand screen" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand man" -l config -d 'Config file' -r -F
complete -c moi -n "__fish_moi_using_subcommand man" -l secrets -d 'Secrets file [default: secrets.toml next to the config file]' -r -F
complete -c moi -n "__fish_moi_using_subcommand man" -l json -d 'Machine-readable JSON output where supported'
complete -c moi -n "__fish_moi_using_subcommand man" -s q -l quiet -d 'Only print warnings and errors'
complete -c moi -n "__fish_moi_using_subcommand man" -s h -l help -d 'Print help'
complete -c moi -n "__fish_moi_using_subcommand man" -s V -l version -d 'Print version'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "init" -d 'Discover the server, write config, install the service, take the first snapshot'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "snapshot" -d 'Capture the full server state into the versioned state dir'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "log" -d 'Every change moi made (what, before → after, why, the copy and the undo) and the snapshots'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "archive" -d 'What moi kept before it removed or replaced something, and emptying it for good'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "undo" -d 'Undo a change moi made, by the code its undo names (without one: what can be undone)'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "diff" -d 'Show what changed in a snapshot (default: the latest)'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "context" -d 'Regenerate CONTEXT.md for AI assistants, or share it with an expiring link'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "notes" -d 'Edit your notes merged into CONTEXT.md'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "audit" -d 'Find what is not backed up, not restorable, lost on reboot, or on the wrong disk'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "clean" -d 'Show what is left over that is nobody\'s and how it goes, and remove it now after a yes'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "keep" -d 'Keep something that is left over as yours: the cleanup leaves it from then on'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "data" -d 'The data that can be had again: list it, declare a path, keep one in the backup, take either back'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "check" -d 'Run health checks'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "monitors" -d 'Uptime Kuma monitors'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "backup" -d 'Back up databases and identity data locally and off-site'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "updates" -d 'The images of your containers: which ones moi keeps up to date, and what is newer. moi updates each night, after the backup: it copies what an app keeps, waits until the app is well on its new image, and puts everything back if it is not'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "push" -d 'Upload the encrypted state bundle off-site'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "pull" -d 'Download the latest state bundle (on a new machine)'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "restore" -d 'Rebuild this machine from a state bundle and the data backup'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "verify" -d 'Check that everything that should run, runs (also after every boot)'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "boot" -d 'The stacks moi brings up after a boot: list them, take one off or put one back'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "recovery-card" -d 'Print what you must keep outside the server to rebuild it'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "firewall" -d 'Host firewall rules managed by moi'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "config" -d 'Configuration'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "secret" -d 'Set, list and unset secrets in secrets.toml without editing it'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "status" -d 'Daemon status, last results and next scheduled jobs'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "doctor" -d 'What this system is, and which parts of moi work on it; offers to install what is missing'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "daemon" -d 'Run the daemon (used by moi.service)'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "uninstall" -d 'Remove moi, then ask about each thing it made outside itself, and whether its history and archive go too'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "ssh" -d 'SSH to this server itself from anywhere, through a tunnel (keys for the devbox: `moi devbox ssh`)'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "cloudflare" -d 'What moi has at Cloudflare: the tunnel, its rules, records, applications and policies'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "route" -d 'Names for the apps: one on the LAN for every container with a page, public ones by `route add`'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "certificate" -d 'The certificate for the names that are answered at home: what there is, or a new one now'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "devbox" -d 'Set up and run a devbox (devbox\'s own commands, with moi\'s firewall and records)'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "mcp" -d 'moi\'s connector for Claude and ChatGPT: what a session may run, and its grants'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "completions" -d 'Print a shell completion script (bash, zsh, fish)'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "screen" -d 'How the server is, at a glance: what `moi` shows without a command'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "man" -d 'Print the man page (roff)'
complete -c moi -n "__fish_moi_using_subcommand help; and not __fish_seen_subcommand_from init snapshot log archive undo diff context notes audit clean keep data check monitors backup updates push pull restore verify boot recovery-card firewall config secret status doctor daemon uninstall ssh cloudflare route certificate devbox mcp completions screen man help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from archive" -f -a "clean" -d 'Remove what it holds for good, once you type delete'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from context" -f -a "share" -d 'Upload CONTEXT.md to the private share bucket and print an expiring link (the first time, asks for the bucket and sets it up)'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from data" -f -a "fungible" -d 'Declare a path data that can be had again: never backed up, never a gap, never cleaned up'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from data" -f -a "keep" -d 'Keep a path in the backup, from the next one on'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from data" -f -a "forget" -d 'Take a path out of the backup, or out of the data that can be had again'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from monitors" -f -a "sync" -d 'Make moi\'s monitors, put them right and clean them up; ask about monitors in their way'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from monitors" -f -a "list" -d 'List monitors and whose each is'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from monitors" -f -a "test" -d 'Send a test through every place moi\'s alerts go'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from monitors" -f -a "manual" -d 'Take over a monitor of moi\'s: moi stops changing it'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from monitors" -f -a "managed" -d 'Give a monitor you took over, or kept, back to moi'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from monitors" -f -a "rename" -d 'Give one of moi\'s monitors your own name, in place (its history stays); moi keeps it'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from updates" -f -a "watch" -d 'Keep these containers up to date'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from updates" -f -a "unwatch" -d 'Update these no more'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from updates" -f -a "now" -d 'Look and update now, as each night'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from updates" -f -a "bump" -d 'Take a newer release that moi does not take by itself: one your compose file pins, a new major version. Asks first'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from boot" -f -a "remove" -d 'Take a stack off what moi brings up after a boot'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from boot" -f -a "add" -d 'Put a stack back on what moi brings up after a boot'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from firewall" -f -a "apply" -d 'Apply the managed chains (auto-rollback when run over SSH)'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from firewall" -f -a "diff" -d 'Show the difference between live and configured rules'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from firewall" -f -a "restore" -d 'Put back the rules a `moi firewall apply` replaced (the saving its change in `moi log` names)'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from firewall" -f -a "status" -d 'Show which firewall is in charge, what moi opened in it, and the state of moi\'s own chains'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from firewall" -f -a "open" -d 'Let a port in, in the firewall that is in charge (firewalld, ufw or moi\'s rules file)'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from firewall" -f -a "close" -d 'Stop letting in a port that `moi firewall open` opened; no other port is ever closed'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "check" -d 'Validate config and secrets, print the effective config (secrets masked)'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "path" -d 'Print the path of the config and secrets files'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from secret" -f -a "set" -d 'Store a secret: asked for without echo, or from --stdin or --from-file'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from secret" -f -a "list" -d 'List the secrets and the settings that use them (never their values)'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from secret" -f -a "unset" -d 'Remove a secret'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from ssh" -f -a "up" -d 'Make this server\'s tunnel, the sign-in in front of the name, its rule and record (idempotent)'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from ssh" -f -a "status" -d 'Connector, rule, record, the look from outside, keys'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from ssh" -f -a "connect" -d 'Print the one command to run on a computer'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from ssh" -f -a "authorize" -d 'Allow a computer\'s key to log in'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from ssh" -f -a "confirm" -d 'Keep a change made over the tunnel'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from ssh" -f -a "down" -d 'Remove what `up` made, at Cloudflare and here; nothing is put back'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from ssh" -f -a "session" -d 'Used by sshd for the terminal in the browser: its lasting session, on this terminal'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from cloudflare" -f -a "status" -d 'Every piece moi has there, what is wrong with it, and what the API token lacks'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from cloudflare" -f -a "r2" -d 'Make moi\'s own R2 buckets, for the backups and for `moi context share`, and guard the free limits'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from route" -f -a "add" -d 'Give an app a name on the internet under your domain at Cloudflare (photos.example.com): a DNS record and this server\'s tunnel at Cloudflare, a sign-in in front of it if only you may open it, the route in your reverse proxy, and a monitor. Shows the plan and asks before anything changes; what a flag leaves out is asked at a terminal'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from route" -f -a "list" -d 'Every name, at home and public, and why a container has none'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from route" -f -a "edit" -d 'Change a name: a public one\'s name, port, sign-in or paths; a name at home\'s first part or port, switched off or on, shown on Homepage or not'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from route" -f -a "remove" -d 'Take a public name away at once: its route in the proxy first (nothing reaches the app through it from then on), then its DNS record and sign-in at Cloudflare, and its monitor'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from route" -f -a "test" -d 'Follow a name from the internet (or the home network) to its container, step by step, and say where it stops; changes nothing'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from route" -f -a "proxy" -d 'moi\'s own reverse proxy, for a server that has none: Traefik, on ports 80 and 443'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from certificate" -f -a "status" -d 'The names it is for, until when it holds, and why the last try failed'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from certificate" -f -a "renew" -d 'Ask Let\'s Encrypt for it now, whatever its dates say'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from certificate" -f -a "dns" -d 'What the ACME client calls for the proof in DNS'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "up" -d 'Set up or rebuild everything on this server'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "down" -d 'Remove what `devbox up` set up on this server; the devbox\'s VM stays unless you ask for it to go'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "update" -d 'Install the newest release of devbox, set it up, and go back if that fails'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "status" -d 'Show the devbox, gateway, routing and health on one screen'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "sleep" -d 'Put the devbox to sleep now, its memory saved; it wakes when you open the editor or a terminal'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "doctor" -d 'Run every check and print the fix for each failure'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "pair" -d 'Let a phone or a computer in: to the devbox, to this server\'s shell, or both'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "ssh" -d 'The keys that may log in over SSH, and how SSH stands: SSH to the devbox (this server itself: `moi ssh`)'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "ntfy" -d 'Where pushes to your phone go: how to subscribe, a test push, a new topic'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "archive" -d 'What devbox kept before it removed or replaced something, and emptying it'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "log" -d 'Show every change devbox made here, with what made it and why'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from devbox" -f -a "password" -d 'Rotate the password that wakes the devbox'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from mcp" -f -a "commands" -d 'Every command and what it is to a session: read, write, waits for you, or not offered'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from mcp" -f -a "grants" -d 'Who holds which grant, and the windows open'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from mcp" -f -a "revoke" -d 'End a grant: its next call is refused, a running exec command stopped'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from mcp" -f -a "passkey" -d 'A one-time link that makes a passkey for moi\'s pages, for when every device is lost'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from mcp" -f -a "pin" -d 'Set or change the moi PIN, for devices where no passkey works'
complete -c moi -n "__fish_moi_using_subcommand help; and __fish_seen_subcommand_from mcp" -f -a "serve" -d 'moi-mcp: the connector\'s front door, as moi-mcp.service runs it'
