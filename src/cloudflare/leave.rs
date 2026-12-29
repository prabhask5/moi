//! Leaving what moi has at Cloudflare: how a removal is said and made, and the tunnel, which goes with
//! the last thing that leads through it (ARCHITECTURE.md § Cloudflare).

use super::pieces::{self, Account, Pieces};
use super::{ApiError, tunnel};
use crate::host::Host;
use crate::routes::Cx;
use crate::talk::{Change, Place, Steps};

/// Words for what is done, or with a dry run would be.
pub(crate) struct Saying {
    pub(crate) dry_run: bool,
    pub(crate) said: Vec<String>,
}

impl Saying {
    /// A change moi makes: on a dry run, its "would" line is said; otherwise it is made and recorded.
    pub(crate) fn change(
        &mut self,
        host: &dyn Host,
        change: Change,
        doing: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        if self.dry_run {
            self.said.push(change.would());
            return Ok(());
        }
        doing()?;
        crate::talk::changed(host, change);
        Ok(())
    }

    /// Work whose own code records what it changes: on a dry run, `what` is said; otherwise only done.
    pub(crate) fn records_itself(
        &mut self,
        what: String,
        doing: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        if self.dry_run {
            self.said.push(format!("would {what}"));
            return Ok(());
        }
        doing()
    }

    pub(crate) fn act(&mut self, what: String, doing: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        if self.dry_run {
            self.said.push(format!("would {what}"));
            return Ok(());
        }
        doing()?;
        self.said.push(what);
        Ok(())
    }
}

pub(crate) fn gone(done: Result<(), ApiError>) -> Result<(), String> {
    match done {
        Ok(()) | Err(ApiError::NotFound) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// With the last name that leads through it the tunnel goes, and with it its connector, the secret, the program
/// and the policies. Nothing happens while a name is left, or a wildcard record of moi's leads to it.
pub(crate) fn leave_tunnel(
    cx: &Cx<'_>,
    account: &Account<'_>,
    pieces: &mut Pieces,
    say: &mut Saying,
) -> Result<(), String> {
    let host = cx.host.as_ref();
    let api = account.api;
    let dry_run = say.dry_run;
    if pieces.uses_tunnel() {
        return Ok(());
    }
    // the last rule went, and no wildcard record leads here: the tunnel goes
    let why = "nothing of moi's goes through this server's tunnel any more";
    if tunnel::there(host) {
        say.records_itself(
            format!(
                "stop and remove {}, the tunnel's secret and cloudflared {}",
                tunnel::SERVICE,
                tunnel::PROGRAM.version
            ),
            || tunnel::down(host),
        )?;
    }
    if let Some(id) = pieces.tunnel.clone() {
        let change = Change::new(
            Place::Cloudflare,
            format!("tunnel {}", pieces::tunnel_name(&cx.loaded.config.server.name)),
            why,
        )
        .before(format!("there (id {id}), with this server connected to it"))
        .undo("none needed: the next public name makes it again (`moi route add`)");
        say.change(host, change, || gone(api.delete_tunnel(account.id, &id)))?;
    }
    for (id, name, what) in [
        (pieces.only_me.clone(), pieces::ONLY_ME, "lets only your address through moi's sign-ins"),
        (pieces.public_api.clone(), pieces::PUBLIC_API, "lets everybody through to the paths other programs need"),
    ] {
        if let Some(id) = id {
            let change = Change::new(Place::Cloudflare, format!("Access policy \"{name}\""), why)
                .before(what)
                .undo("none needed: the next public name makes it again (`moi route add`)");
            say.change(host, change, || gone(api.delete_access(account.id, "policies", &id)))?;
        }
    }
    if pieces.otp.is_some() {
        say.said.push(
            "sign-in by a code sent by e-mail (one-time PIN) stays switched on for the Cloudflare account: other applications of yours may use it"
                .to_string(),
        );
    }
    *pieces = Pieces::default();
    if !dry_run {
        pieces.save(cx.db);
        cx.db.unset_setting(crate::cloudflare::STANDING);
    }
    Ok(())
}

/// The steps a fresh account needs at Cloudflare before Access can be used, with the values to type
/// (Cloudflare's documentation, "Create a Zero Trust organization"), for a message that stops a
/// command: `again` is the command that goes on once the organisation is there.
pub(crate) fn organisation_steps(server: &str, again: &str) -> String {
    let steps = Steps::new(
        "At Cloudflare: make the account's Zero Trust organisation (free, a few minutes)",
        format!("{again} finds the organisation and goes on."),
        format!("Cloudflare can take a minute after the last click: run {again} again. If the onboarding stopped at the payment step, finish it: the Free plan needs that step and charges nothing."),
    )
    .why("The sign-in in front of a name (Cloudflare Access) is part of Zero Trust, and this Cloudflare account has no Zero Trust organisation yet. What moi uses there is in the Free plan.")
    .open("Cloudflare dashboard", "https://dash.cloudflare.com/")
    .step("Sign in, choose the account your domain is in, then select Zero Trust in the menu on the left.")
    .step(format!(
        "On the onboarding screen, type a team name: any name not taken, for example {server}. It becomes {server}.cloudflareaccess.com, the address of the sign-in page."
    ))
    .careful(
        "Choose the Zero Trust Free plan, and go through the step that asks for payment details.",
        "Cloudflare asks for them even for the Free plan and charges nothing for it; a paid plan chosen here costs money.",
    )
    .step("Finish the onboarding, until Zero Trust's overview opens.");
    format!(
        "This Cloudflare account has no Zero Trust organisation yet: make it, then run {again} again.\n{}",
        steps.render(crate::talk::width())
    )
}
