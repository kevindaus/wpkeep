//! Reads two of WordPress's files as text. Nothing in them is ever run.

use sha2::{Digest, Sha256};

/// A part of a PHP file that matters here.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Word(String),
    Variable(String),
    /// Nothing if PHP would have to work out the value.
    Text(Option<String>),
    Sign(char),
}

/// Which database `wp-config.php` names, hashed like every adapter does it. The
/// password isn't used. Nothing unless all parts are written plainly and only
/// once, because a wrong guess would look like another site.
pub fn database_hash(file: &[u8]) -> Option<String> {
    let parts = parts(str::from_utf8(file).ok()?)?;
    let values = [
        constant(&parts, "DB_HOST")?,
        constant(&parts, "DB_NAME")?,
        table_prefix(&parts)?,
    ];
    Some(hex(Sha256::digest(values.join("\0"))))
}

pub fn hex(digest: impl AsRef<[u8]>) -> String {
    let digits = digest.as_ref().iter().map(|byte| format!("{byte:02x}"));
    digits.collect()
}

/// The version in `wp-includes/version.php`.
pub fn wordpress_version(file: &[u8]) -> Option<String> {
    // Only the beginning is read, so it may end inside a comment or a letter.
    let text = String::from_utf8_lossy(file);
    let value = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("$wp_version"))
        .find_map(|rest| rest.trim_start().strip_prefix('='))?
        .trim()
        .trim_end_matches(';')
        .trim_matches(['\'', '"']);
    let usual = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+');
    let is_version = value.starts_with(|c: char| c.is_ascii_digit())
        && value.len() <= 32
        && value.chars().all(usual);
    is_version.then(|| value.to_owned())
}

fn constant<'a>(parts: &'a [Part], name: &str) -> Option<&'a str> {
    let mut found = None;
    for at in 0..parts.len() {
        let [
            Part::Word(word),
            Part::Sign('('),
            Part::Text(Some(named)),
            rest @ ..,
        ] = &parts[at..]
        else {
            continue;
        };
        if !word.eq_ignore_ascii_case("define") || named != name {
            continue;
        }
        let [
            Part::Sign(','),
            Part::Text(Some(value)),
            Part::Sign(')' | ','),
            ..,
        ] = rest
        else {
            return None;
        };
        if found.replace(value.as_str()).is_some() {
            return None;
        }
    }
    found
}

fn table_prefix(parts: &[Part]) -> Option<&str> {
    let mut found = None;
    for at in 0..parts.len() {
        if parts[at] != Part::Variable("table_prefix".to_owned()) {
            continue;
        }
        let [
            Part::Sign('='),
            Part::Text(Some(value)),
            Part::Sign(';'),
            ..,
        ] = &parts[at + 1..]
        else {
            return None;
        };
        if found.replace(value.as_str()).is_some() {
            return None;
        }
    }
    found
}

/// Splits PHP into parts, without comments. Nothing if it uses writing that
/// this simple reader doesn't know.
fn parts(file: &str) -> Option<Vec<Part>> {
    let mut rest = file.trim_start_matches('\u{feff}').trim_start();
    rest = rest.strip_prefix("<?php")?;
    let mut parts = Vec::new();
    while let Some(first) = rest.chars().next() {
        if rest.starts_with("?>") || rest.starts_with("<<<") {
            return None;
        }
        if first.is_whitespace() {
            rest = &rest[first.len_utf8()..];
        } else if rest.starts_with("//") || (first == '#' && !rest.starts_with("#[")) {
            let end = rest.find('\n').unwrap_or(rest.len());
            if rest[..end].contains("?>") {
                return None;
            }
            rest = &rest[end..];
        } else if rest.starts_with("/*") {
            rest = &rest[2 + rest[2..].find("*/")? + 2..];
        } else if matches!(first, '\'' | '"') {
            let (text, after) = text(&rest[1..], first)?;
            parts.push(Part::Text(text));
            rest = after;
        } else if first == '$' || is_letter(first) {
            let from = usize::from(first == '$');
            let end = rest[from..]
                .find(|c: char| !is_letter(c) && !c.is_ascii_digit())
                .map_or(rest.len(), |end| from + end);
            let word = rest[from..end].to_owned();
            parts.push(if first == '$' {
                Part::Variable(word)
            } else {
                Part::Word(word)
            });
            rest = &rest[end..];
        } else {
            parts.push(Part::Sign(first));
            rest = &rest[first.len_utf8()..];
        }
    }
    Some(parts)
}

fn is_letter(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}

/// Reads up to the closing quote.
fn text(rest: &str, quote: char) -> Option<(Option<String>, &str)> {
    let mut value = String::new();
    let mut is_plain = true;
    let mut chars = rest.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            _ if c == quote => return Some((is_plain.then_some(value), &rest[at + 1..])),
            '\\' => {
                let (_, next) = chars.next()?;
                if quote == '"' {
                    is_plain = false;
                } else if !matches!(next, '\\' | '\'') {
                    value.push('\\');
                }
                value.push(next);
            }
            '$' if quote == '"' => is_plain = false,
            _ => value.push(c),
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const USUAL: &str = "<?php
/** The name, not define( 'DB_NAME', 'comment' ); */
define( 'DB_NAME', 'shop' );
define( 'DB_USER', 'it\\'s' );
// define( 'DB_NAME', 'old' );
# define( 'DB_HOST', 'old' );
define(\"DB_HOST\", \"localhost\");
$table_prefix = 'wp_';
if ( ! defined( 'ABSPATH' ) ) { define( 'ABSPATH', __DIR__ . '/' ); }
require_once ABSPATH . 'wp-settings.php';
";

    fn expected(parts: [&str; 3]) -> Option<String> {
        let digest = Sha256::digest(parts.join("\0"));
        Some(digest.iter().map(|byte| format!("{byte:02x}")).collect())
    }

    #[test]
    fn plain_settings_are_recognized() {
        let right = expected(["localhost", "shop", "wp_"]);
        assert_eq!(database_hash(USUAL.as_bytes()), right);
        let windows = USUAL.replace('\n', "\r\n");
        assert_eq!(database_hash(windows.as_bytes()), right);
        let odd = USUAL.replace("'shop'", r"'a\\b\'c\d'");
        assert_eq!(
            database_hash(odd.as_bytes()),
            expected(["localhost", r"a\b'c\d", "wp_"])
        );
    }

    #[test]
    fn anything_unclear_gives_no_answer() {
        for (from, to) in [
            ("'shop'", "getenv('DB')"),
            ("'shop'", "'shop' . '_live'"),
            ("'shop'", "$name"),
            ("\"localhost\"", "\"$host\""),
            ("\"localhost\"", "\"a\\x41\""),
            ("'wp_'", "'wp_' . $n"),
            ("$table_prefix = ", "$table_prefix .= "),
            ("define( 'DB_USER'", "define( 'DB_NAME'"),
            ("$table_prefix", "$other"),
            ("'wp_';", "'wp_'; $table_prefix = 'x_';"),
            ("<?php", "Hello <?php"),
            ("require_once", "$x = <<<END\ndefine\nEND;\nrequire_once"),
            ("'wp-settings.php'", "'wp-settings.php"),
        ] {
            assert!(USUAL.contains(from), "{from}");
            assert_eq!(
                database_hash(USUAL.replacen(from, to, 1).as_bytes()),
                None,
                "{to}"
            );
        }
        assert_eq!(database_hash(b"<?php \xff"), None);
        assert_eq!(database_hash(b""), None);
    }

    #[test]
    fn a_version_is_only_a_version() {
        let version = |line: &str| wordpress_version(format!("<?php\n{line}\n").as_bytes());
        assert_eq!(version("$wp_version = '7.0.1';").unwrap(), "7.0.1");
        assert_eq!(
            version("$wp_version='7.1-beta2-1';").unwrap(),
            "7.1-beta2-1"
        );
        for bad in [
            "$wp_version = $x;",
            "$wp_version = '<b>7';",
            "$wp_db_version = 1;",
            "",
        ] {
            assert_eq!(version(bad), None, "{bad}");
        }
    }
}
