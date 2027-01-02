//! Turns what WPKeep read from a site into a list of what is wrong with it.
//! The rules are the same whichever connection the answers came through.

use serde::{Deserialize, Serialize};
use time::{Date, Duration, Month, OffsetDateTime};

use crate::{
    contracts::Environment,
    operations::{CronStatusOutput, PhpSource, Registration, SiteHealthOutput, SystemInfoOutput},
};

/// WordPress reports a task after five minutes. Quiet sites are often that
/// late without harm.
const LATE_AFTER: Duration = Duration::hours(1);

/// Until when PHP's makers repair security flaws, from
/// <https://www.php.net/supported-versions.php>. Add new versions, and leave
/// out old ones: anything below the first line is out of support.
const PHP: [((u32, u32), i32); 4] = [
    ((8, 3), 2027),
    ((8, 4), 2028),
    ((8, 5), 2029),
    ((8, 6), 2030),
];

/// What WPKeep knows about a site. Nothing stands for an answer it lacks.
#[derive(Clone, Copy, Debug)]
pub struct Known<'a> {
    pub environment: Environment,
    pub info: Option<&'a SystemInfoOutput>,
    pub settings: Option<&'a SiteHealthOutput>,
    /// The scheduled tasks, and when they were read. A task that was on time
    /// then isn't late because the answer is old.
    pub tasks: Option<(&'a CronStatusOutput, OffsetDateTime)>,
    pub outside: Option<&'a Outside>,
}

/// What any visitor can find out about a website. Nothing stands for what
/// WPKeep can't tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outside {
    pub certificate: Option<Certificate>,
    pub leads_to_https: Option<bool>,
    pub log_is_public: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certificate {
    #[serde(with = "time::serde::rfc3339")]
    pub from: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub until: OffsetDateTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Check {
    ErrorsShown,
    OpenRegistration,
    Https,
    PhpSupport,
    LateTasks,
    HiddenFromSearch,
    /// Whether anyone can open WordPress's error log.
    PublicLog,
    Certificate,
    HttpsRedirect,
}

/// The order is the one in which findings are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Needs fixing soon.
    Problem,
    /// Can wait.
    Advice,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case", tag = "check")]
pub enum Finding {
    /// Visitors can see PHP's messages, which can hold paths and passwords.
    ErrorsShown,
    /// Anyone can make an account that can change the site.
    OpenRegistration { role: String },
    /// One of WordPress's two addresses starts with `http://`.
    Https { address: String },
    /// PHP's makers no longer repair security flaws in this version.
    PhpSupport { version: String, source: PhpSource },
    LateTasks {
        count: u32,
        #[serde(with = "time::serde::rfc3339")]
        #[cfg_attr(feature = "typescript", ts(type = "string"))]
        since: OffsetDateTime,
    },
    /// A live site asks search engines to stay away.
    HiddenFromSearch,
    /// Anyone can open `wp-content/debug.log`.
    PublicLog,
    /// Renewal is normally over by now.
    Certificate {
        #[serde(with = "time::serde::rfc3339")]
        #[cfg_attr(feature = "typescript", ts(type = "string"))]
        until: OffsetDateTime,
    },
    /// The address without encryption shows the site instead of leading to
    /// the secure one.
    HttpsRedirect,
}

impl Finding {
    #[must_use]
    pub const fn check(&self) -> Check {
        match self {
            Self::ErrorsShown => Check::ErrorsShown,
            Self::OpenRegistration { .. } => Check::OpenRegistration,
            Self::Https { .. } => Check::Https,
            Self::PhpSupport { .. } => Check::PhpSupport,
            Self::LateTasks { .. } => Check::LateTasks,
            Self::HiddenFromSearch => Check::HiddenFromSearch,
            Self::PublicLog => Check::PublicLog,
            Self::Certificate { .. } => Check::Certificate,
            Self::HttpsRedirect => Check::HttpsRedirect,
        }
    }

    #[must_use]
    pub const fn level(&self) -> Level {
        match self {
            Self::ErrorsShown
            | Self::PublicLog
            | Self::OpenRegistration { .. }
            | Self::Https { .. }
            | Self::Certificate { .. } => Level::Problem,
            Self::HttpsRedirect
            | Self::PhpSupport { .. }
            | Self::LateTasks { .. }
            | Self::HiddenFromSearch => Level::Advice,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Problems first.
    pub findings: Vec<Finding>,
    /// What WPKeep can't tell. That never counts as healthy.
    pub unknown: Vec<Check>,
}

/// What a check says. Nothing means that it can't tell.
type Verdict = Option<Result<(), Finding>>;

#[must_use]
pub fn examine(known: Known<'_>, now: OffsetDateTime) -> Report {
    let settings = known.settings;
    let https = settings.and_then(https);
    // A site without HTTPS has that finding, and needs no second one.
    let secured = |verdict: Verdict| match https {
        Some(Err(_)) => Some(Ok(())),
        _ => verdict,
    };
    let verdicts: [(Check, Verdict); 9] = [
        (
            Check::ErrorsShown,
            settings
                .and_then(|s| s.errors_shown)
                .map(|shown| fine_unless(shown, Finding::ErrorsShown)),
        ),
        (
            Check::OpenRegistration,
            settings
                .and_then(|s| s.registration.as_ref())
                .map(registration),
        ),
        (
            Check::PublicLog,
            known
                .outside
                .and_then(|outside| outside.log_is_public)
                .map(|public| fine_unless(public, Finding::PublicLog)),
        ),
        (
            Check::Certificate,
            known
                .outside
                .and_then(|outside| outside.certificate)
                .map(|dates| certificate(dates, now))
                .or_else(|| secured(None)),
        ),
        (
            Check::HttpsRedirect,
            secured(
                known
                    .outside
                    .and_then(|outside| outside.leads_to_https)
                    .map(|leads| fine_unless(!leads, Finding::HttpsRedirect)),
            ),
        ),
        (Check::Https, https.clone()),
        (
            Check::PhpSupport,
            known.info.and_then(|info| php_support(info, now)),
        ),
        (
            Check::LateTasks,
            known
                .tasks
                .map(|(tasks, read_at)| late_tasks(tasks, read_at)),
        ),
        (Check::HiddenFromSearch, hidden_from_search(known)),
    ];
    let mut report = Report::default();
    for (check, verdict) in verdicts {
        match verdict {
            Some(Ok(())) => {}
            Some(Err(finding)) => report.findings.push(finding),
            None => report.unknown.push(check),
        }
    }
    report.findings.sort_by_key(Finding::level);
    report
}

fn fine_unless(wrong: bool, finding: Finding) -> Result<(), Finding> {
    if wrong { Err(finding) } else { Ok(()) }
}

fn registration(registration: &Registration) -> Result<(), Finding> {
    match registration {
        // The two roles that WordPress itself warns about.
        Registration::Open { role } if matches!(role.as_str(), "administrator" | "editor") => {
            Err(Finding::OpenRegistration { role: role.clone() })
        }
        Registration::Open { .. } | Registration::Closed => Ok(()),
    }
}

fn https(settings: &SiteHealthOutput) -> Verdict {
    let addresses = [&settings.home, &settings.address];
    let plain = addresses.into_iter().flatten().find(|address| {
        address
            .get(..7)
            .is_some_and(|start| start.eq_ignore_ascii_case("http://"))
    });
    match plain {
        Some(address) => Some(Err(Finding::Https {
            address: address.clone(),
        })),
        None if addresses.iter().all(|address| address.is_some()) => Some(Ok(())),
        None => None,
    }
}

/// Certificates are renewed well before they end, and the short ones of today
/// can't wait for a fixed number of days.
fn certificate(dates: Certificate, now: OffsetDateTime) -> Result<(), Finding> {
    let lifetime: Duration = dates.until - dates.from;
    let soon = Duration::days(14).min(lifetime / 5);
    fine_unless(
        dates.until - now < soon,
        Finding::Certificate { until: dates.until },
    )
}

fn php_support(info: &SystemInfoOutput, now: OffsetDateTime) -> Verdict {
    let mut parts = info.php_version.split('.');
    let mut number = || parts.next()?.parse::<u32>().ok();
    let version = (number()?, number()?);
    let ended = match PHP.iter().find(|(known, _)| *known == version) {
        Some((_, year)) => {
            let last_day = Date::from_calendar_date(*year, Month::December, 31).ok()?;
            now.date() > last_day
        }
        None if version < PHP[0].0 => true,
        // Newer than this WPKeep.
        None => return None,
    };
    Some(fine_unless(
        ended,
        Finding::PhpSupport {
            version: info.php_version.clone(),
            source: info.php_source,
        },
    ))
}

fn late_tasks(tasks: &CronStatusOutput, read_at: OffsetDateTime) -> Result<(), Finding> {
    // The longest overdue comes first.
    let Some(first) = tasks.overdue_tasks.first() else {
        return Ok(());
    };
    let named = tasks
        .overdue_tasks
        .iter()
        .filter(|task| read_at - task.due_at > LATE_AFTER)
        .count();
    if named == 0 {
        return Ok(());
    }
    Err(Finding::LateTasks {
        // The answer names only some of them if there are many.
        count: if named == tasks.overdue_tasks.len() {
            tasks.overdue
        } else {
            u32::try_from(named).unwrap_or(u32::MAX)
        },
        since: first.due_at,
    })
}

fn hidden_from_search(known: Known<'_>) -> Verdict {
    // Other sites should be hidden.
    if known.environment != Environment::Production {
        return Some(Ok(()));
    }
    let hidden = known.settings?.hidden_from_search?;
    Some(fine_unless(hidden, Finding::HiddenFromSearch))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::{CronTask, ErrorLog};

    fn now() -> OffsetDateTime {
        // 2 January 2027.
        OffsetDateTime::from_unix_timestamp(1_798_860_000).unwrap()
    }

    fn info(php: &str) -> SystemInfoOutput {
        SystemInfoOutput {
            wordpress_small_update: None,
            wordpress_updates_itself: None,
            wordpress_version: "7.0".to_owned(),
            wordpress_update: None,
            php_version: php.to_owned(),
            php_source: PhpSource::Website,
            multisite: false,
        }
    }

    fn healthy() -> SiteHealthOutput {
        SiteHealthOutput {
            errors_shown: Some(false),
            error_log: Some(ErrorLog::Off),
            registration: Some(Registration::Closed),
            home: Some("https://a.test".to_owned()),
            address: Some("https://a.test/wp".to_owned()),
            hidden_from_search: Some(false),
        }
    }

    fn tasks(minutes_late: &[i64]) -> CronStatusOutput {
        let overdue_tasks: Vec<_> = minutes_late
            .iter()
            .map(|minutes| CronTask {
                hook: "task".to_owned(),
                due_at: now() - Duration::minutes(*minutes),
            })
            .collect();
        CronStatusOutput {
            disabled: Some(false),
            address: None,
            scheduled: 200,
            overdue: u32::try_from(overdue_tasks.len()).unwrap(),
            overdue_tasks,
            next_at: None,
        }
    }

    fn with(settings: &SiteHealthOutput, environment: Environment) -> Report {
        let known = Known {
            environment,
            info: Some(&info("8.4.2")),
            settings: Some(settings),
            tasks: Some((&tasks(&[]), now())),
            outside: Some(&good_outside()),
        };
        examine(known, now())
    }

    fn live(settings: &SiteHealthOutput) -> Report {
        with(settings, Environment::Production)
    }

    fn days(from: i64, until: i64) -> Certificate {
        Certificate {
            from: now() + Duration::days(from),
            until: now() + Duration::days(until),
        }
    }

    fn good_outside() -> Outside {
        Outside {
            certificate: Some(days(-30, 60)),
            leads_to_https: Some(true),
            log_is_public: Some(false),
        }
    }

    #[test]
    fn a_healthy_site_has_no_findings() {
        assert_eq!(live(&healthy()), Report::default());
    }

    #[test]
    fn each_setting_is_judged() {
        let report = live(&SiteHealthOutput {
            errors_shown: Some(true),
            error_log: Some(ErrorLog::Usual),
            registration: Some(Registration::Open {
                role: "administrator".to_owned(),
            }),
            home: Some("https://a.test".to_owned()),
            address: Some("HTTP://a.test".to_owned()),
            hidden_from_search: Some(true),
        });
        assert_eq!(
            report.findings,
            [
                Finding::ErrorsShown,
                Finding::OpenRegistration {
                    role: "administrator".to_owned()
                },
                Finding::Https {
                    address: "HTTP://a.test".to_owned()
                },
                Finding::HiddenFromSearch,
            ]
        );
        assert!(report.unknown.is_empty());
    }

    #[test]
    fn what_is_normal_is_no_finding() {
        let mut settings = healthy();
        settings.registration = Some(Registration::Open {
            role: "subscriber".to_owned(),
        });
        settings.hidden_from_search = Some(true);
        assert_eq!(with(&settings, Environment::Staging), Report::default());
    }

    #[test]
    fn what_is_missing_is_never_healthy() {
        let nothing = Known {
            environment: Environment::Production,
            info: None,
            settings: None,
            tasks: None,
            outside: None,
        };
        let report = examine(nothing, now());
        assert!(report.findings.is_empty());
        assert_eq!(report.unknown.len(), 9);

        // One secure address says nothing about the other.
        let mut settings = healthy();
        settings.home = None;
        assert_eq!(live(&settings).unknown, [Check::Https]);
    }

    #[test]
    fn what_visitors_see_is_judged() {
        let bad = Outside {
            certificate: Some(days(-80, 10)),
            leads_to_https: Some(false),
            log_is_public: Some(true),
        };
        let report = |settings: &SiteHealthOutput, outside| {
            let known = Known {
                environment: Environment::Production,
                info: Some(&info("8.4.2")),
                settings: Some(settings),
                tasks: Some((&tasks(&[]), now())),
                outside,
            };
            examine(known, now())
        };
        let until = now() + Duration::days(10);
        assert_eq!(
            report(&healthy(), Some(&bad)).findings,
            [
                Finding::PublicLog,
                Finding::Certificate { until },
                Finding::HttpsRedirect
            ]
        );
        // Without HTTPS, that is the only finding about it.
        let mut plain = healthy();
        plain.home = Some("http://a.test".to_owned());
        let nothing = Outside {
            certificate: None,
            leads_to_https: None,
            log_is_public: Some(false),
        };
        let without = report(&plain, Some(&nothing));
        assert_eq!(without.findings.len(), 1);
        assert!(without.unknown.is_empty());
        // It has a certificate, and only its settings are behind.
        let found = report(&plain, Some(&bad)).findings;
        assert!(found.contains(&Finding::Certificate { until }));
        assert!(!found.contains(&Finding::HttpsRedirect));
    }

    #[test]
    fn a_certificate_ends_soon_for_its_length() {
        let ends_soon = |from, until| certificate(days(from, until), now()).is_err();
        // A year, 90 days and 45 days.
        assert!(!ends_soon(-350, 15));
        assert!(ends_soon(-352, 13));
        assert!(!ends_soon(-75, 15));
        assert!(!ends_soon(-35, 10));
        assert!(ends_soon(-37, 8));
        assert!(ends_soon(-90, -1));
        // Six days.
        assert!(!ends_soon(-4, 2));
        assert!(ends_soon(-5, 1));
    }

    #[test]
    fn php_is_old_after_its_last_day() {
        let ended = |version: &str, now: OffsetDateTime| {
            php_support(&info(version), now).map(|verdict| verdict.is_err())
        };
        assert_eq!(ended("7.4.33", now()), Some(true));
        assert_eq!(ended("8.2.30", now()), Some(true));
        assert_eq!(ended("8.3.6-1ubuntu2", now()), Some(false));
        assert_eq!(ended("8.10.1", now()), None);
        assert_eq!(ended("unknown", now()), None);
        let last = Date::from_calendar_date(2027, Month::December, 31).unwrap();
        assert_eq!(ended("8.3.6", last.midnight().assume_utc()), Some(false));
        let after = last.next_day().unwrap().midnight().assume_utc();
        assert_eq!(ended("8.3.6", after), Some(true));
    }

    #[test]
    fn tasks_are_late_after_an_hour() {
        let late = |tasks: &CronStatusOutput| match late_tasks(tasks, now()) {
            Err(Finding::LateTasks { count, since }) => Some((count, since)),
            _ => None,
        };
        assert_eq!(late(&tasks(&[60, 5])), None);
        let since = now() - Duration::minutes(90);
        assert_eq!(late(&tasks(&[90, 61, 5])), Some((2, since)));
        let mut many = tasks(&[90, 90]);
        many.overdue = 3000;
        assert_eq!(late(&many), Some((3000, since)));
    }
}
