use std::collections::VecDeque;

use time::OffsetDateTime;

const MOST_LINES: usize = 200;
const LONGEST_LINE: usize = 500;

/// One step of connecting, for the user to read. Only WPKeep writes these, in
/// its own words. They stay in memory, and never hold a secret or raw output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    pub at: OffsetDateTime,
    pub kind: LogKind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogKind {
    Step,
    Failed,
    Connected,
}

/// The latest lines of one connection.
#[derive(Default)]
pub(super) struct Log(VecDeque<LogLine>);

impl Log {
    pub fn add(&mut self, kind: LogKind, text: &str) {
        if self.0.len() == MOST_LINES {
            self.0.pop_front();
        }
        self.0.push_back(LogLine {
            at: OffsetDateTime::now_utc(),
            kind,
            text: text
                .chars()
                .filter(|c| !c.is_control())
                .take(LONGEST_LINE)
                .collect(),
        });
    }

    pub fn lines(&self) -> Vec<LogLine> {
        self.0.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_stays_small_and_plain() {
        let mut log = Log::default();
        for number in 0..=MOST_LINES {
            log.add(LogKind::Step, &format!("{number}\n\u{1b}[31m"));
        }
        let lines = log.lines();
        assert_eq!(lines.len(), MOST_LINES);
        assert_eq!(lines[0].text, "1[31m");
        log.add(LogKind::Failed, &"a".repeat(LONGEST_LINE * 2));
        assert_eq!(log.lines().pop().unwrap().text.len(), LONGEST_LINE);
    }
}
