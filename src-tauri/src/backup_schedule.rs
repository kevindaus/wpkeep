//! When a backup or a run of updates is due. In this computer's own time, so that "at 2:00" stays
//! at 2:00 when the clocks change.

use jiff::{ToSpan, ZonedDateTime, civil::Time};
use time::{Duration, OffsetDateTime};
use wpkeep_core::operations::BackupSchedule;
use wpkeep_infra::{BackupRecord, BackupState, UpdateRunRecord};

/// After a failure, such as a computer that is offline.
const TRY_AGAIN_AFTER: Duration = Duration::minutes(30);
/// For one time in the schedule.
const MOST_TRIES: usize = 3;

/// One that a schedule asked for, or that came in its place.
#[derive(Clone, Copy, Debug)]
pub struct Attempt {
    started_at: OffsetDateTime,
    ended_at: Option<OffsetDateTime>,
    has_failed: bool,
}

impl From<&BackupRecord> for Attempt {
    fn from(backup: &BackupRecord) -> Self {
        Self {
            started_at: backup.started_at,
            ended_at: backup.ended_at,
            has_failed: backup.state == BackupState::Failed,
        }
    }
}

impl From<&UpdateRunRecord> for Attempt {
    fn from(run: &UpdateRunRecord) -> Self {
        Self {
            started_at: run.started_at,
            ended_at: run.ended_at,
            has_failed: run.has_failed,
        }
    }
}

/// Whether a site's turn has come. `chosen_at` is when the user chose the
/// schedule, and `attempts` are those so far.
pub fn is_due(
    schedule: BackupSchedule,
    chosen_at: OffsetDateTime,
    attempts: &[Attempt],
    now: &ZonedDateTime,
) -> bool {
    let Some(planned) = last_planned(schedule, now) else {
        return false;
    };
    if planned <= chosen_at {
        return false;
    }
    let since: Vec<_> = attempts
        .iter()
        .filter(|attempt| attempt.started_at >= planned)
        .collect();
    let all_failed = since.iter().all(|attempt| attempt.has_failed);
    let last = since
        .iter()
        .map(|attempt| attempt.ended_at.unwrap_or(attempt.started_at))
        .max();
    let waited =
        last.is_none_or(|last| in_utc(now).is_some_and(|now| now - last >= TRY_AGAIN_AFTER));
    all_failed && since.len() < MOST_TRIES && waited
}

/// The last time that the schedule names, up to now.
fn last_planned(schedule: BackupSchedule, now: &ZonedDateTime) -> Option<OffsetDateTime> {
    let (day, at) = match schedule {
        BackupSchedule::Never => return None,
        BackupSchedule::Day { at } => (None, at),
        BackupSchedule::Week { day, at } => (Some(day), at),
    };
    let at = Time::new(
        i8::try_from(at / 60).ok()?,
        i8::try_from(at % 60).ok()?,
        0,
        0,
    )
    .ok()?;
    // Today's time may still come, so a week needs one day more.
    (0..=7).find_map(|ago| {
        let date = now.date().checked_sub(ago.days()).ok()?;
        let is_the_day =
            day.is_none_or(|day| date.weekday().to_monday_zero_offset() == day.cast_signed());
        // A time that the clocks skip becomes the one just after.
        let planned = date
            .to_datetime(at)
            .to_zoned_datetime(now.time_zone().clone())
            .ok()?;
        (is_the_day && planned <= *now)
            .then(|| in_utc(&planned))
            .flatten()
    })
}

fn in_utc(at: &ZonedDateTime) -> Option<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp(at.timestamp().as_second()).ok()
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;
    use wpkeep_core::{
        contracts::{BackupId, SiteId},
        operations::BackupScope,
    };
    use wpkeep_infra::{BackupContents, StartedBy};

    use super::*;

    const LONG_AGO: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;
    const AT_TWO: BackupSchedule = BackupSchedule::Day { at: 120 };

    fn at(text: &str) -> ZonedDateTime {
        text.parse().unwrap()
    }

    fn attempt(state: BackupState, started_at: OffsetDateTime) -> BackupRecord {
        BackupRecord {
            id: BackupId::random(),
            site_id: SiteId::random(),
            site_name: String::new(),
            started_by: StartedBy::Schedule,
            scope: BackupScope::Content,
            state,
            problem: None,
            started_at,
            ended_at: Some(started_at),
            file: "x".into(),
            size: 0,
            contents: BackupContents::default(),
            changed_files: 0,
            wordpress_version: None,
            plugins: None,
            is_kept: false,
        }
    }

    #[test]
    fn a_time_counts_where_the_computer_is() {
        // Manila is eight hours ahead.
        let now = at("2026-12-30T01:59:59+08:00[Asia/Manila]");
        assert_eq!(
            last_planned(AT_TWO, &now),
            Some(datetime!(2026-12-28 18:00 UTC))
        );
        let now = at("2026-12-30T02:00:00+08:00[Asia/Manila]");
        assert_eq!(
            last_planned(AT_TWO, &now),
            Some(datetime!(2026-12-29 18:00 UTC))
        );
        assert_eq!(last_planned(BackupSchedule::Never, &now), None);

        // 30 December 2026 is a Wednesday.
        let week = |day| last_planned(BackupSchedule::Week { day, at: 180 }, &now);
        assert_eq!(week(1), Some(datetime!(2026-12-28 19:00 UTC)));
        assert_eq!(week(2), Some(datetime!(2026-12-22 19:00 UTC)));
        assert_eq!(week(3), Some(datetime!(2026-12-23 19:00 UTC)));

        // Berlin skips from 2:00 to 3:00.
        let now = at("2026-03-29T12:00:00+02:00[Europe/Berlin]");
        let half_past = BackupSchedule::Day { at: 150 };
        assert_eq!(
            last_planned(half_past, &now),
            Some(datetime!(2026-03-29 1:30 UTC))
        );
    }

    #[test]
    fn a_missed_backup_is_due_until_it_is_there() {
        let now = at("2026-12-30T09:00:00+00:00[UTC]");
        let due = |backups: &[&BackupRecord]| {
            let attempts: Vec<_> = backups.iter().map(|&one| one.into()).collect();
            is_due(AT_TWO, LONG_AGO, &attempts, &now)
        };
        assert!(due(&[]));
        let yesterday = attempt(BackupState::Complete, datetime!(2026-12-29 2:00 UTC));
        assert!(due(&[&yesterday]));
        for state in [
            BackupState::Complete,
            BackupState::Running,
            // The user stopped it.
            BackupState::Cancelled,
        ] {
            assert!(!due(&[&attempt(state, datetime!(2026-12-30 3:00 UTC))]));
        }
    }

    #[test]
    fn a_failure_is_tried_again_later_and_not_for_ever() {
        let now = at("2026-12-30T09:00:00+00:00[UTC]");
        let failed = |at| attempt(BackupState::Failed, at);
        let early = failed(datetime!(2026-12-30 2:00 UTC));
        let late = failed(datetime!(2026-12-30 8:45 UTC));
        let due = |backups: &[&BackupRecord]| {
            let attempts: Vec<_> = backups.iter().map(|&one| one.into()).collect();
            is_due(AT_TWO, LONG_AGO, &attempts, &now)
        };
        assert!(due(&[&early]));
        assert!(!due(&[&late, &early]));
        assert!(due(&[&early, &early]));
        assert!(!due(&[&early, &early, &early]));
    }

    #[test]
    fn a_new_schedule_starts_with_its_next_time() {
        let chosen = datetime!(2026-12-30 8:00 UTC);
        let now = |text| is_due(AT_TWO, chosen, &[], &at(text));
        assert!(!now("2026-12-30T09:00:00+00:00[UTC]"));
        assert!(now("2026-12-31T02:00:00+00:00[UTC]"));
    }
}
