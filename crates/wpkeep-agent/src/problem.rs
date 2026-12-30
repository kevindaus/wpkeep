//! Why WordPress doesn't start, in WPKeep's own words.

use serde::Deserialize;

const LONGEST: usize = 255;

/// What the agent found out. A site can put anything here, so every part is
/// checked before it is shown.
#[derive(Clone, Debug, Deserialize)]
pub struct Problem {
    reason: String,
    function: Option<String>,
    file: Option<String>,
    line: Option<u32>,
}

impl Problem {
    pub fn explain(&self) -> String {
        let reason = match self.reason.as_str() {
            "no_wordpress" => {
                return "The agent's folder isn't next to WordPress. Move it into the folder that holds wp-load.php.".to_owned();
            }
            "stopped" => {
                return "WordPress didn't finish starting on this site. A plugin or the theme may have stopped it.".to_owned();
            }
            "database" => return "WordPress can't reach its database.".to_owned(),
            "no_config" => "It has no wp-config.php.".to_owned(),
            "no_tables" => {
                "Its database has no WordPress tables with the prefix from wp-config.php."
                    .to_owned()
            }
            "php_too_old" => "The website's PHP is too old for it.".to_owned(),
            "no_mysql" => "The website's PHP has no MySQL extension.".to_owned(),
            "memory" => "PHP ran out of memory.".to_owned(),
            "time" => "It took longer than the host allows.".to_owned(),
            "syntax" => "PHP couldn't read one of its files.".to_owned(),
            "missing_file" => "It needs a file that is missing.".to_owned(),
            "missing_function" => match self.function.as_deref().filter(|name| is_function(name)) {
                Some(name) => format!(
                    "PHP doesn't know the function {name}(). A PHP extension may be missing."
                ),
                None => STOPPED.to_owned(),
            },
            _ => STOPPED.to_owned(),
        };
        let place = match (self.file.as_deref().filter(|file| is_file(file)), self.line) {
            (Some(file), Some(line)) => format!(" This happened in {file}, line {line}."),
            _ => String::new(),
        };
        format!("WordPress couldn't start on this site. {reason}{place}")
    }
}

const STOPPED: &str = "Its code stopped with an error.";

fn is_function(name: &str) -> bool {
    let usual = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '\\');
    !name.is_empty() && name.len() <= LONGEST && name.chars().all(usual)
}

fn is_file(name: &str) -> bool {
    let usual = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_');
    name.len() <= LONGEST && name.ends_with(".php") && name.chars().all(usual)
}

/// One odd plugin must not hide the whole list.
pub fn tidy(text: &str) -> String {
    let plain: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(LONGEST)
        .collect();
    plain.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn explain(problem: serde_json::Value) -> String {
        serde_json::from_value::<Problem>(problem)
            .unwrap()
            .explain()
    }

    #[test]
    fn a_problem_names_its_place() {
        let text = explain(json!({
            "reason": "missing_function", "function": "mb_x",
            "file": "wp-content/plugins/a/a.php", "line": 3,
        }));
        assert_eq!(
            text,
            "WordPress couldn't start on this site. PHP doesn't know the function mb_x(). A PHP extension may be missing. This happened in wp-content/plugins/a/a.php, line 3."
        );
    }

    #[test]
    fn a_site_cannot_put_its_own_words_in_a_message() {
        for text in [
            explain(json!({"reason": "Call this number"})),
            explain(json!({"reason": "error", "file": "call this number.php", "line": 1})),
            explain(json!({"reason": "missing_function", "function": "call this number"})),
        ] {
            assert_eq!(
                text,
                "WordPress couldn't start on this site. Its code stopped with an error."
            );
        }
    }
}
