//! Reads the settings that matter for a site's health through WP-CLI.

use serde_json::Value;
use wpkeep_core::{
    contracts::{Result, RunContext},
    operations::{ErrorLog, Registration, SiteHealthOutput},
};

use crate::{
    SshConnection,
    cron::{Constant, constants, is_true},
    run::Output,
    wordpress::{Site, find_address, find_json, succeed, tidy},
};

impl Site {
    pub async fn health(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<SiteHealthOutput> {
        let option = |name| self.wp(&["option", "get", name, "--format=json"]);
        let home = option("home")?;
        let address = option("siteurl")?;
        let can_register = option("users_can_register")?;
        let role = option("default_role")?;
        let public = option("blog_public")?;
        // Only these names. The file also holds the site's passwords.
        let constants_used = self.wp(&[
            "config",
            "list",
            "WP_DEBUG",
            "WP_DEBUG_DISPLAY",
            "WP_DEBUG_LOG",
            "WP_ENVIRONMENT_TYPE",
            "WP_DEVELOPMENT_MODE",
            "WP_CONTENT_DIR",
            "--strict",
            "--format=json",
        ])?;
        let (home, address, can_register, role, public, constants_used) = tokio::try_join!(
            // Every site has this one, so without it WordPress didn't start.
            succeed(connection, &home, context),
            connection.run(&address, context),
            connection.run(&can_register, context),
            connection.run(&role, context),
            connection.run(&public, context),
            connection.run(&constants_used, context),
        )?;
        let debug = constants(&constants_used).map(|found| Debug::new(&found));
        Ok(SiteHealthOutput {
            errors_shown: debug.and_then(|debug| debug.shown),
            error_log: debug.and_then(|debug| debug.log),
            registration: registration(&can_register, &role.stdout),
            home: find_address(&home.stdout),
            address: find_address(&address.stdout),
            hidden_from_search: switch(&public.stdout).map(|is_public| !is_public),
        })
    }
}

/// How WordPress treats PHP's messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Debug {
    shown: Option<bool>,
    log: Option<ErrorLog>,
}

impl Debug {
    /// Follows `wp_initial_constants` and `wp_debug_mode` in WordPress.
    fn new(found: &[Constant]) -> Self {
        let value = |name: &str| {
            let constant = found.iter().find(|constant| constant.name == name)?;
            Some(&constant.value)
        };
        let is = |name: &str, words: &[&str]| {
            value(name)
                .and_then(Value::as_str)
                .is_some_and(|word| words.contains(&word))
        };
        let is_on = match value("WP_DEBUG") {
            Some(debug) => is_true(debug),
            None => Some(
                is("WP_ENVIRONMENT_TYPE", &["development"])
                    || is("WP_DEVELOPMENT_MODE", &["core", "plugin", "theme", "all"]),
            ),
        };
        match is_on {
            Some(true) => Self {
                shown: match value("WP_DEBUG_DISPLAY") {
                    None => Some(true),
                    // Then PHP's own setting counts, which WPKeep can't see.
                    Some(Value::Null) => None,
                    Some(shown) => is_true(shown),
                },
                log: log(value("WP_DEBUG_LOG"), value("WP_CONTENT_DIR").is_some()),
            },
            Some(false) => Self {
                shown: Some(false),
                log: Some(ErrorLog::Off),
            },
            None => Self {
                shown: None,
                log: None,
            },
        }
    }
}

fn log(setting: Option<&Value>, content_is_elsewhere: bool) -> Option<ErrorLog> {
    let usual = if content_is_elsewhere {
        ErrorLog::Elsewhere
    } else {
        ErrorLog::Usual
    };
    Some(match setting {
        None | Some(Value::Null | Value::Bool(false)) => ErrorLog::Off,
        Some(Value::Bool(true)) => usual,
        Some(Value::Number(number)) if number.as_u64() == Some(1) => usual,
        Some(Value::Number(_)) => ErrorLog::Off,
        Some(Value::String(text)) => match text.to_lowercase().as_str() {
            "true" | "1" => usual,
            "" | "0" => ErrorLog::Off,
            _ => ErrorLog::Elsewhere,
        },
        Some(_) => return None,
    })
}

fn registration(can_register: &Output, role: &[u8]) -> Option<Registration> {
    // In a network, WordPress works this one out and answers with a real true
    // or false. WP-CLI takes that false for an option that doesn't exist.
    let is_false = String::from_utf8_lossy(&can_register.stderr)
        .contains("Could not get 'users_can_register' option");
    let is_true = can_register.stdout.trim_ascii_end().ends_with(b"true");
    if is_false || !is_true && !switch(&can_register.stdout)? {
        return Some(Registration::Closed);
    }
    let role = find_json::<String>(role).pop()?;
    let role = Some(tidy(&role)).filter(|role| !role.is_empty())?;
    Some(Registration::Open { role })
}

/// WordPress keeps these options as `"1"`, `"0"` or an empty text.
fn switch(output: &[u8]) -> Option<bool> {
    find_json::<String>(output)
        .into_iter()
        .rev()
        .find_map(|text| match text.as_str() {
            "1" => Some(true),
            "0" | "" => Some(false),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn debug(constants: Value) -> (Option<bool>, Option<ErrorLog>) {
        let found: Vec<_> = constants
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, value)| Constant {
                name: name.clone(),
                value: value.clone(),
            })
            .collect();
        let debug = Debug::new(&found);
        (debug.shown, debug.log)
    }

    #[test]
    fn debugging_is_read_as_wordpress_does() {
        use ErrorLog::{Elsewhere, Off, Usual};
        let hidden = (Some(false), Some(Off));
        assert_eq!(debug(json!({})), hidden);
        // Without WP_DEBUG, the other two do nothing.
        let rest = json!({ "WP_DEBUG": false, "WP_DEBUG_DISPLAY": true, "WP_DEBUG_LOG": true });
        assert_eq!(debug(rest), hidden);
        assert_eq!(debug(json!({ "WP_DEBUG": true })), (Some(true), Some(Off)));
        // PHP takes any text but these two as true.
        assert_eq!(debug(json!({ "WP_DEBUG": "false" })).0, Some(true));
        assert_eq!(debug(json!({ "WP_DEBUG": "0" })), hidden);
        assert_eq!(
            debug(json!({ "WP_ENVIRONMENT_TYPE": "development" })).0,
            Some(true)
        );
        assert_eq!(debug(json!({ "WP_ENVIRONMENT_TYPE": "staging" })), hidden);
        assert_eq!(
            debug(json!({ "WP_DEVELOPMENT_MODE": "theme" })).0,
            Some(true)
        );
        for (display, shown) in [(json!(false), Some(false)), (json!(null), None)] {
            let found = debug(json!({ "WP_DEBUG": true, "WP_DEBUG_DISPLAY": display }));
            assert_eq!(found.0, shown);
        }
        for (log, expected) in [
            (json!(true), Usual),
            (json!("TRUE"), Usual),
            (json!(1), Usual),
            (json!(""), Off),
            (json!("/home/site/php.log"), Elsewhere),
        ] {
            let found = debug(json!({ "WP_DEBUG": true, "WP_DEBUG_LOG": log }));
            assert_eq!(found.1, Some(expected), "{log}");
        }
        let moved = json!({ "WP_DEBUG": true, "WP_DEBUG_LOG": true, "WP_CONTENT_DIR": "/a" });
        assert_eq!(debug(moved).1, Some(Elsewhere));
    }

    #[test]
    fn options_are_found_among_other_output() {
        assert_eq!(switch(br#"[] "hello" "1""#), Some(true));
        assert_eq!(switch(br#""0""#), Some(false));
        assert_eq!(switch(b"Error"), None);
        let answer = |stdout: &str, stderr: &str| Output {
            exit_code: Some(0),
            stdout: stdout.into(),
            stderr: stderr.into(),
        };
        let open = |role: &[u8]| registration(&answer("\"1\"", ""), role);
        let editor = Some(Registration::Open {
            role: "editor".to_owned(),
        });
        assert_eq!(open(br#""hello" "editor""#), editor);
        assert_eq!(open(b""), None);
        let closed = Some(Registration::Closed);
        assert_eq!(registration(&answer("\"0\"", ""), b""), closed);
        assert_eq!(registration(&answer("", ""), br#""editor""#), None);
        // A network.
        assert_eq!(registration(&answer("true\n", ""), br#""editor""#), editor);
        let missing = "Error: Could not get 'users_can_register' option. Does it exist?";
        assert_eq!(registration(&answer("", missing), b""), closed);
    }
}
