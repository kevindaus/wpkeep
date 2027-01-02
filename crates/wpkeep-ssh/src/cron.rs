//! Reads WordPress's scheduled tasks through WP-CLI.

use serde::Deserialize;
use serde_json::Value;
use time::OffsetDateTime;
use wpkeep_core::{
    contracts::{Effect, ErrorCode, Result, Risk, RunContext, WpKeepError, interrupted_effect},
    operations::{CronRunOutput, CronStatusOutput, CronTask, MOST_NAMED_TASKS},
};

use crate::{
    SshConnection,
    run::Output,
    wordpress::{
        Site, failure, find_address, find_json, succeed, tidy, unreadable, why_php_stopped,
    },
};

/// WordPress itself calls a task late after this long. A task that is due this
/// minute is about to run.
const LATE_AFTER: time::Duration = time::Duration::minutes(1);

/// Older versions ignore WordPress's lock, so a task could run twice.
const OLDEST_TO_RUN_TASKS: (u32, u32) = (3, 0);

#[derive(Deserialize)]
struct TaskRow {
    hook: String,
    time: i64,
}

#[derive(Deserialize)]
pub struct Constant {
    pub name: String,
    pub value: Value,
}

impl Site {
    /// Which scheduled tasks are overdue.
    pub async fn cron(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<CronStatusOutput> {
        let list = self.wp(&[
            "cron",
            "event",
            "list",
            "--fields=hook,time",
            "--format=json",
        ])?;
        let disabled = self.wp(&[
            "config",
            "list",
            "DISABLE_WP_CRON",
            "--strict",
            "--format=json",
        ])?;
        let address = self.wp(&["option", "get", "siteurl", "--format=json"])?;
        let (list, disabled, address) = tokio::try_join!(
            succeed(connection, &list, context),
            connection.run(&disabled, context),
            connection.run(&address, context),
        )?;
        // Something else may have printed an empty list.
        let rows = find_json::<Vec<TaskRow>>(&list.stdout)
            .into_iter()
            .max_by_key(Vec::len)
            .ok_or_else(unreadable)?;
        let mut status = judge(rows, OffsetDateTime::now_utc());
        status.disabled = is_disabled(&disabled);
        status.address = find_address(&address.stdout);
        Ok(status)
    }

    /// Runs what is overdue, with the site's plugins, as the website does.
    pub async fn run_cron(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<CronRunOutput> {
        if self.wp_cli_version < OLDEST_TO_RUN_TASKS {
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                "To run tasks over SSH, the server needs WP-CLI 3.0 or newer.",
            ));
        }
        let command = self.wp_with_plugins(&["cron", "event", "run", "--due-now"])?;
        ran(&connection.run(&command, context).await?)
    }
}

fn ran(output: &Output) -> Result<CronRunOutput> {
    let says = |part: &str| {
        [&output.stdout, &output.stderr]
            .iter()
            .any(|text| String::from_utf8_lossy(text).contains(part))
    };
    if output.exit_code != Some(0) {
        let Some(reason) = why_php_stopped(output) else {
            return Err(failure(output));
        };
        return Err(WpKeepError::new(
            ErrorCode::WordpressError,
            Effect::Partial,
            format!(
                "WordPress stopped with an error when WPKeep ran its tasks over SSH, so some may not have run. {reason}"
            ),
        ));
    }
    if says("Success: Executed a total of") {
        Ok(CronRunOutput::Ran)
    } else if says("already in progress") {
        Ok(CronRunOutput::Locked)
    } else {
        // A task can end PHP early without an error.
        Err(WpKeepError::new(
            ErrorCode::InvalidResponse,
            interrupted_effect(Risk::Change),
            "WPKeep can't tell whether the tasks ran.",
        ))
    }
}

fn judge(rows: Vec<TaskRow>, now: OffsetDateTime) -> CronStatusOutput {
    let mut tasks: Vec<_> = rows
        .into_iter()
        .filter_map(|row| {
            Some(CronTask {
                hook: Some(tidy(&row.hook)).filter(|hook| !hook.is_empty())?,
                due_at: OffsetDateTime::from_unix_timestamp(row.time).ok()?,
            })
        })
        .collect();
    tasks.sort_by_key(|task| task.due_at);
    let overdue = tasks.partition_point(|task| now - task.due_at > LATE_AFTER);
    let count = |number| u32::try_from(number).unwrap_or(u32::MAX);
    CronStatusOutput {
        disabled: None,
        address: None,
        scheduled: count(tasks.len()),
        overdue: count(overdue),
        next_at: tasks.get(overdue).map(|task| task.due_at),
        overdue_tasks: {
            tasks.truncate(overdue.min(MOST_NAMED_TASKS));
            tasks
        },
    }
}

/// Nothing if the answer doesn't say.
fn is_disabled(output: &Output) -> Option<bool> {
    constants(output)?
        .iter()
        .find(|constant| constant.name == "DISABLE_WP_CRON")
        .map_or(Some(false), |constant| is_true(&constant.value))
}

/// The answer to `wp config list`, which leaves out what isn't set. Nothing if
/// the settings can't be read.
pub fn constants(output: &Output) -> Option<Vec<Constant>> {
    let found: Vec<_> = find_json::<Vec<Constant>>(&output.stdout)
        .into_iter()
        .flatten()
        .collect();
    let none_is_set =
        || String::from_utf8_lossy(&output.stderr).contains("No matching entries found");
    (!found.is_empty() || none_is_set()).then_some(found)
}

/// As PHP sees it.
pub fn is_true(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(*value),
        Value::Number(value) => Some(value.as_f64() != Some(0.0)),
        Value::String(value) => Some(!matches!(value.as_str(), "" | "0")),
        Value::Null => Some(false),
        Value::Array(_) | Value::Object(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overdue_tasks_come_first_and_are_counted() {
        let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        let row = |hook: &str, ago: i64| TaskRow {
            hook: hook.to_owned(),
            time: now.unix_timestamp() - ago,
        };
        let status = judge(
            vec![
                row("later", -600),
                row("late\n", 120),
                row("this_minute", 30),
                row("latest", 9000),
                row("", 9000),
            ],
            now,
        );
        let hooks: Vec<_> = status.overdue_tasks.iter().map(|task| &task.hook).collect();
        assert_eq!(hooks, ["latest", "late"]);
        assert_eq!((status.scheduled, status.overdue), (4, 2));
        assert_eq!(status.next_at, Some(now - time::Duration::seconds(30)));

        let many = (0..200).map(|_| row("stuck", 500)).collect();
        let status = judge(many, now);
        assert_eq!(status.overdue, 200);
        assert_eq!(status.overdue_tasks.len(), MOST_NAMED_TASKS);
        assert_eq!(status.next_at, None);
    }

    #[test]
    fn what_wp_cli_says_about_a_run() {
        let read = |exit_code, stdout: &str, stderr: &str| {
            ran(&Output {
                exit_code: Some(exit_code),
                stdout: stdout.into(),
                stderr: stderr.into(),
            })
        };
        let done =
            "Executed the cron event 'a' in 0.001s.\nSuccess: Executed a total of 1 cron event.";
        assert_eq!(read(0, done, "Notice"), Ok(CronRunOutput::Ran));
        let locked = "Warning: A cron event run is already in progress; skipping.";
        assert_eq!(read(0, "", locked), Ok(CronRunOutput::Locked));
        assert_eq!(read(0, "", "").unwrap_err().effect, Effect::Unknown);
        let crash = "PHP Fatal error:  Uncaught Error: Call to undefined function nope() in /a/wp-content/t.php:5";
        let error = read(255, "", crash).unwrap_err();
        assert_eq!(error.effect, Effect::Partial);
        assert!(error.message.contains("nope()"), "{}", error.message);
    }

    #[test]
    fn the_setting_is_read_as_php_does() {
        let read = |stdout: &str, stderr: &str| {
            is_disabled(&Output {
                exit_code: Some(0),
                stdout: stdout.into(),
                stderr: stderr.into(),
            })
        };
        let set = |value: &str| format!(r#"noise [{{"name":"DISABLE_WP_CRON","value":{value}}}]"#);
        for (value, expected) in [
            ("true", true),
            ("false", false),
            ("\"true\"", true),
            ("\"\"", false),
            ("1", true),
            ("0", false),
        ] {
            assert_eq!(read(&set(value), ""), Some(expected), "{value}");
        }
        let missing = "Error: No matching entries found in 'wp-config.php'.";
        assert_eq!(read("", missing), Some(false));
        assert_eq!(read("", "Error: Something else."), None);
    }
}
