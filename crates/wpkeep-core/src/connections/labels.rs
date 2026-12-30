//! The category and tags that a user gives a site.

use std::collections::BTreeSet;

use super::invalid;
use crate::contracts::Result;

const LONGEST: usize = 40;
const MOST_TAGS: usize = 30;

/// An empty category means none.
pub(super) fn category(category: Option<String>) -> Result<Option<String>> {
    label(&category.unwrap_or_default())
}

/// Lowercase, so that "Live" and "live" are one tag. Empty ones are dropped.
pub(super) fn tags(tags: Vec<String>) -> Result<Vec<String>> {
    let mut clean = BTreeSet::new();
    for tag in tags {
        clean.extend(label(&tag.to_lowercase())?);
    }
    if clean.len() > MOST_TAGS {
        return Err(invalid("A site can have at most 30 tags."));
    }
    Ok(clean.into_iter().collect())
}

fn label(text: &str) -> Result<Option<String>> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // The interface lists tags with commas between them.
    if text.chars().count() > LONGEST || text.chars().any(|c| c.is_control() || c == ',') {
        return Err(invalid(
            "Use at most 40 characters for a tag or category, without commas.",
        ));
    }
    Ok((!text.is_empty()).then_some(text))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn owned(tags: &[&str]) -> Vec<String> {
        tags.iter().map(|&tag| tag.to_owned()).collect()
    }

    #[test]
    fn tags_are_tidied_and_not_repeated() {
        assert_eq!(
            tags(owned(&[" Live ", "live", "care   plan", "", "ÉTÉ"])).unwrap(),
            owned(&["care plan", "live", "été"])
        );
    }

    #[test]
    fn an_empty_category_is_none() {
        assert_eq!(category(None).unwrap(), None);
        assert_eq!(category(Some("  ".to_owned())).unwrap(), None);
        assert_eq!(
            category(Some(" Run  Cloud ".to_owned()))
                .unwrap()
                .as_deref(),
            Some("Run Cloud")
        );
    }

    #[test]
    fn unusable_labels_are_refused() {
        for bad in ["a,b", "a\u{7}b", &"x".repeat(41)] {
            assert!(tags(owned(&[bad])).is_err());
            assert!(category(Some(bad.to_owned())).is_err());
        }
        let many: Vec<_> = (0..31).map(|n| n.to_string()).collect();
        assert!(tags(many).is_err());
    }
}
