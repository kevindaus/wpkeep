//! Changes a WordPress site through WP-CLI. Every change follows the same steps:
//! see that the site is as the user saw it, change it, and read the result.

use std::collections::BTreeSet;

use serde::Deserialize;
use wpkeep_core::{
    contracts::{Effect, ErrorCode, Result, RunContext, WpKeepError},
    operations::{
        NoInput, PluginsSwitchOutput, SiteCheckOutput, ThemeState, ThemesActivateInput,
        ThemesListOutput, UpdateInput, WordpressUpdateInput,
    },
};

use crate::{
    SshConnection,
    command::Command,
    run::Output,
    wordpress::{NO_CRON, Site, failure, find_address, find_json, why_php_stopped},
};

/// What to do with which plugins.
#[derive(Clone, Copy)]
pub enum Switch<'a> {
    On(&'a [String]),
    Off { files: &'a [String], all: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plugin,
    Theme,
}

/// What WP-CLI would update.
#[derive(Deserialize)]
struct Offer {
    version: String,
    update_version: String,
}

/// What WordPress.org offers for WordPress itself.
#[derive(Deserialize)]
struct WordpressOffer {
    version: String,
}

/// Both steps are one command, so a lost connection can't come between them.
/// The second runs in any case: WP-CLI can also fail after the files are new,
/// and on an old WordPress it finds nothing to do.
///
/// Plugins and themes have no part in this, and a broken one could stop it.
const UPDATE_WORDPRESS: &str = r#"wp=$1
path=$2
version=$3
cron=$4
set -- "$path" --skip-packages --skip-plugins --skip-themes "$cron" core
"$wp" "$@" update "--version=$version"
"$wp" "$@" update-db"#;

impl Site {
    /// Whether WordPress starts with everything that is switched on.
    pub async fn check(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<SiteCheckOutput> {
        let home = self.wp_with_plugins(&["option", "get", "home", "--format=json"])?;
        let output = connection.run(&home, context).await?;
        // A plugin can end PHP early without an error.
        let started = output.exit_code == Some(0) && find_address(&output.stdout).is_some();
        let problem = (!started).then(|| {
            let error = failure(&output);
            if error.code == ErrorCode::WordpressError {
                error.message
            } else {
                "WordPress didn't finish starting on this site. A plugin or the theme may have stopped it.".to_owned()
            }
        });
        Ok(SiteCheckOutput { problem })
    }

    /// Switches plugins on or off, all of them or none if the site isn't as
    /// the user saw it.
    pub async fn switch(
        &self,
        switch: Switch<'_>,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<PluginsSwitchOutput> {
        self.refuse_a_network(connection, context).await?;
        let before = self.plugins(connection, context).await?.plugins;
        let (files, on) = match switch {
            Switch::On(files) => (files, true),
            Switch::Off { files, .. } => (files, false),
        };
        let fit = files.iter().all(|file| {
            before
                .iter()
                .any(|plugin| plugin.file == *file && plugin.active != on)
        });
        let active: BTreeSet<_> = before
            .into_iter()
            .filter(|plugin| plugin.active)
            .map(|plugin| plugin.file)
            .collect();
        let others = matches!(switch, Switch::Off { all: true, .. }) && active.len() != files.len();
        if others || !fit {
            return Err(changed_since());
        }

        let words = if on {
            ["plugin", "activate"]
        } else {
            ["plugin", "deactivate"]
        };
        let mut left: Vec<_> = files.iter().collect();
        let mut one_by_one = false;
        let mut started = self.starts(connection, context).await?;
        loop {
            // A plugin can need another one that comes later, so what is left
            // gets another turn for as long as that helps. One that fails can
            // also end the whole command, so then each gets its own.
            let size = if one_by_one { 1 } else { left.len() };
            let mut last = None;
            for names in left.chunks(size) {
                let output = self
                    .change(started, &words, names, connection, context)
                    .await?;
                last = Some(output);
            }
            let now: BTreeSet<_> = self
                .plugins(connection, context)
                .await
                .map_err(after_a_change)?
                .plugins
                .into_iter()
                .filter(|plugin| plugin.active)
                .map(|plugin| plugin.file)
                .collect();
            let count = left.len();
            left.retain(|file| now.contains(*file) != on);
            if left.is_empty() {
                return Ok(PluginsSwitchOutput {
                    before: active.into_iter().collect(),
                });
            }
            let helped = left.len() < count;
            if helped || (count > 1 && !one_by_one) {
                one_by_one |= !helped;
                started = self
                    .starts(connection, context)
                    .await
                    .map_err(after_a_change)?;
                continue;
            }
            return Err(if now == active {
                refused(last.as_ref())
            } else {
                partly_done(left.len(), last.as_ref())
            });
        }
    }

    pub async fn use_theme(
        &self,
        ThemesActivateInput { folder, instead_of }: &ThemesActivateInput,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<NoInput> {
        self.refuse_a_network(connection, context).await?;
        let before = self.themes(connection, context).await?;
        let installed = before.themes.iter().any(|theme| theme.folder == *folder);
        if !installed || active_theme(&before) != Some(instead_of) || folder == instead_of {
            return Err(changed_since());
        }
        let starts = self.starts(connection, context).await?;
        let output = self
            .change(
                starts,
                &["theme", "activate"],
                &[folder],
                connection,
                context,
            )
            .await?;
        let after = self
            .themes(connection, context)
            .await
            .map_err(after_a_change)?;
        if active_theme(&after) == Some(folder) {
            Ok(NoInput {})
        } else {
            Err(refused(Some(&output)))
        }
    }

    /// Updates one plugin or theme to the version that the user saw.
    pub async fn update(
        &self,
        kind: Kind,
        UpdateInput { name, from, to }: &UpdateInput,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<NoInput> {
        self.refuse_a_network(connection, context).await?;
        let before = self.version(kind, name, connection, context).await?;
        if before.as_ref() != Some(from) {
            return Err(changed_since());
        }
        let what = if kind == Kind::Plugin {
            "plugin"
        } else {
            "theme"
        };
        let starts = self.starts(connection, context).await?;

        // Goes through the same steps as the update, so it also asks
        // WordPress.org again if the site hasn't for a while. The update then
        // finds the same version.
        let preview = [what, "update", "--dry-run", "--format=json"];
        let preview = self.for_change(starts, &preview)?.value("", name)?;
        let output = connection.run(&preview, context).await?;
        let offer = find_json::<Vec<Offer>>(&output.stdout)
            .into_iter()
            .flatten()
            .next();
        match offer {
            Some(offer) if offer.version == *from && offer.update_version == *to => {}
            Some(_) => return Err(changed_since()),
            None => {
                return Err(match why_no_update(&output) {
                    Some(reason) => refused_because(reason),
                    None => changed_since(),
                });
            }
        }

        let output = self
            .change(starts, &[what, "update"], &[name], connection, context)
            .await?;
        let after = self.version(kind, name, connection, context).await;
        let after = after.map_err(after_a_change)?;
        // Some name another version inside than the one they are offered as.
        if after.as_ref().is_some_and(|version| version != from) {
            return Ok(NoInput {});
        }
        let reason = why_no_update(&output);
        let said_done = String::from_utf8_lossy(&output.stderr).contains("Success: Updated 1");
        Err(match (after, said_done) {
            (Some(_), false) => reason.map_or_else(|| refused(Some(&output)), refused_because),
            (Some(_), true) => partial(
                "WordPress says it made the update, but the version is still the same.".to_owned(),
            ),
            (None, _) => partial(format!(
                "The {what} is gone after a failed update. {}",
                reason.unwrap_or("Install it again in the WordPress dashboard.")
            )),
        })
    }

    /// Updates WordPress to the version that the user saw.
    pub async fn update_wordpress(
        &self,
        WordpressUpdateInput { from, to }: &WordpressUpdateInput,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<NoInput> {
        self.refuse_a_network(connection, context).await?;
        if self.wordpress_version(connection, context).await? != *from {
            return Err(changed_since());
        }
        // Asks WordPress.org again, like the dry run for a plugin.
        let offers = self.wp(&["core", "check-update", "--format=json"])?;
        let offers = connection.run(&offers, context).await?;
        let is_offered = find_json::<Vec<WordpressOffer>>(&offers.stdout)
            .into_iter()
            .flatten()
            .any(|offer| offer.version == *to);
        if !is_offered {
            return Err(changed_since());
        }

        let update = self
            .script(UPDATE_WORDPRESS)?
            .value("", to)?
            .option(NO_CRON)
            .finishes_wordpress();
        let output = connection.run(&update, context).await;
        let output = output.map_err(after_a_change)?;
        let after = self.wordpress_version(connection, context).await;
        if after.map_err(after_a_change)? != *to {
            // WordPress writes its version last, so an old version can also
            // mean that only some of the files are new.
            return Err(match why_wordpress_stayed(&output) {
                Some(reason) => refused_because(reason),
                None => partial(
                    "The update didn't finish. Some of WordPress's files may already be new. Check the site, and run the update again.".to_owned(),
                ),
            });
        }
        let check = self.wp(&["core", "update-db", "--dry-run"])?;
        let check = connection.run(&check, context).await;
        let is_whole = check.is_ok_and(|check| {
            String::from_utf8_lossy(&check.stdout).contains("already at latest db version")
        });
        if is_whole {
            Ok(NoInput {})
        } else {
            Err(partial(
                "WordPress is new, but its database may not be. Open the site's dashboard, which offers to update it.".to_owned(),
            ))
        }
    }

    pub(crate) async fn version(
        &self,
        kind: Kind,
        name: &str,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<Option<String>> {
        Ok(match kind {
            Kind::Plugin => {
                let list = self.plugins(connection, context).await?.plugins;
                let mut found = list.into_iter().filter(|plugin| plugin.file == name);
                found.next().map(|plugin| plugin.version)
            }
            Kind::Theme => {
                let list = self.themes(connection, context).await?.themes;
                let mut found = list.into_iter().filter(|theme| theme.folder == name);
                found.next().map(|theme| theme.version)
            }
        })
    }

    /// Whether a change can load the plugins and the theme, which lets plugins
    /// set things up and clean up. If they keep WordPress from starting,
    /// switching them must work without.
    async fn starts(&self, connection: &SshConnection, context: &RunContext) -> Result<bool> {
        let starts = self.check(connection, context).await?.problem.is_none();
        if !starts {
            context.step("WordPress doesn't start with its plugins, so they are left out.");
        }
        Ok(starts)
    }

    /// Runs one change. How it ended counts for little, because a plugin can
    /// break the end of a change that worked. The caller reads the site.
    async fn change(
        &self,
        starts: bool,
        words: &[&'static str],
        names: &[&String],
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<Output> {
        let mut command = self.for_change(starts, words)?;
        for name in names {
            command = command.value("", name)?;
        }
        let output = connection.run(&command.finishes(), context).await;
        output.map_err(after_a_change)
    }

    fn for_change(&self, starts: bool, words: &[&'static str]) -> Result<Command> {
        if starts {
            self.wp_with_plugins(words)
        } else {
            self.wp(words)
        }
    }

    pub(crate) async fn refuse_a_network(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<()> {
        if self.is_multisite(connection, context).await? {
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                "This is a network of several sites. WPKeep can't change its plugins and themes yet.",
            ));
        }
        Ok(())
    }
}

fn active_theme(list: &ThemesListOutput) -> Option<&String> {
    list.themes
        .iter()
        .find(|theme| theme.state == ThemeState::Active)
        .map(|theme| &theme.folder)
}

fn changed_since() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidInput,
        "This site has changed since WPKeep last read it.",
    )
}

/// The command was sent, so whatever goes wrong now says nothing about it.
pub(crate) fn after_a_change(mut error: WpKeepError) -> WpKeepError {
    error.effect = Effect::Unknown;
    error
}

fn refused(output: Option<&Output>) -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::WordpressError,
        with_reason("WordPress didn't make this change.", output),
    )
}

fn refused_because(reason: &str) -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::WordpressError,
        format!("WordPress didn't make this change. {reason}"),
    )
}

/// Recognizes the usual reasons by their text. The text itself goes nowhere.
/// A site in another language gives none of them.
fn why_no_update(output: &Output) -> Option<&'static str> {
    let text = String::from_utf8_lossy(&output.stderr);
    let says = |part: &str| text.contains(part);
    if says("Download failed") {
        Some("The download failed. A paid one may need its licence renewed.")
    } else if says("Could not copy file")
        || says("Could not create directory")
        || says("Could not remove the old")
        || says("Unable to connect to the filesystem")
    {
        Some("This account may not write to the site's folders, or the disk is full.")
    } else if says("package could not be installed") || says("Incompatible Archive") {
        Some("The download isn't a package that WordPress can use.")
    } else if says("requires PHP version") {
        Some("The new version needs a newer PHP.")
    } else if says("VCS checkout") {
        Some("It is under version control, so it is updated from there.")
    } else {
        None
    }
}

/// The reasons that WordPress finds before it changes the first file.
fn why_wordpress_stayed(output: &Output) -> Option<&'static str> {
    let text = String::from_utf8_lossy(&output.stderr);
    let says = |part: &str| text.contains(part);
    if says("requires PHP version") {
        Some("The new version needs a newer PHP.")
    } else if says("requires MySQL version") {
        Some("The new version needs a newer database server.")
    } else if says("PHP extension") {
        Some("The new version needs a PHP extension that the server doesn't have.")
    } else if says("Another update is currently in progress") {
        Some("Another update is running on the site. Try again in 15 minutes.")
    } else if says("Download failed") || says("cURL error") {
        Some("The download failed.")
    } else if says("could not be unpacked") || says("Incompatible Archive") {
        Some("The download isn't a package that WordPress can use.")
    } else {
        None
    }
}

pub(crate) fn partial(message: String) -> WpKeepError {
    WpKeepError::new(ErrorCode::PartialFailure, Effect::Partial, message)
}

fn partly_done(left: usize, output: Option<&Output>) -> WpKeepError {
    let message = format!("{left} of the plugins could not be switched.");
    partial(with_reason(&message, output))
}

fn with_reason(message: &str, output: Option<&Output>) -> String {
    match output.and_then(why_php_stopped) {
        Some(reason) => format!("{message} {reason}"),
        None => message.to_owned(),
    }
}
