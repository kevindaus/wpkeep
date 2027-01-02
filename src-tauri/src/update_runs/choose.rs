//! What a run that nobody watches may update.

use std::collections::BTreeMap;

use wpkeep_core::operations::{
    Plugin, SystemInfoOutput, Theme, UpdateKind, UpdateSettings, WordpressReleases,
    is_small_release,
};

use crate::views::{UpdateItem, UpdateRunStage, UpdateRunView, UpdateState};

/// A version that couldn't be installed this often isn't tried any more.
const MOST_FAILURES: usize = 2;

/// In the order in which they run.
pub fn choose(
    settings: &UpdateSettings,
    info: &SystemInfoOutput,
    plugins: &[Plugin],
    themes: &[Theme],
    past: &[UpdateRunView],
) -> Vec<UpdateItem> {
    let item = |kind, name: &str, label: &str, from: &str, to: &str| UpdateItem {
        kind,
        name: name.to_owned(),
        label: label.to_owned(),
        from: from.to_owned(),
        to: to.to_owned(),
        state: UpdateState::Waiting,
        message: None,
    };
    let plugins = plugins
        .iter()
        .filter(|_| settings.plugins)
        .filter_map(|one| {
            let to = one.update.as_ref()?;
            Some(item(
                UpdateKind::Plugin,
                &one.file,
                &one.name,
                &one.version,
                to,
            ))
        });
    let themes = themes.iter().filter(|_| settings.themes).filter_map(|one| {
        let to = one.update.as_ref()?;
        Some(item(
            UpdateKind::Theme,
            &one.folder,
            &one.name,
            &one.version,
            to,
        ))
    });
    let from = &info.wordpress_version;
    let newest = info.wordpress_update.as_ref();
    let small = info
        .wordpress_small_update
        .as_ref()
        .or(newest.filter(|to| is_small_release(from, to)));
    let wordpress = match settings.wordpress {
        WordpressReleases::None => None,
        WordpressReleases::Small => small,
        WordpressReleases::All => newest.or(small),
    };
    let wordpress = wordpress.map(|to| item(UpdateKind::Wordpress, "", "WordPress", from, to));
    let bad = bad_versions(past);
    plugins
        .chain(themes)
        .chain(wordpress)
        .filter(|one| !settings.leaves_out(one.kind, &one.name))
        .filter(|one| {
            let failures = bad.get(&(one.kind, one.name.as_str(), one.to.as_str()));
            failures.is_none_or(|&times| times < MOST_FAILURES)
        })
        .collect()
}

/// How often each version failed. One that broke the site counts as often as
/// it takes.
fn bad_versions(past: &[UpdateRunView]) -> BTreeMap<(UpdateKind, &str, &str), usize> {
    let mut bad = BTreeMap::new();
    for run in past {
        for item in &run.items {
            let times = match item.state {
                UpdateState::PutBack | UpdateState::Unsure => MOST_FAILURES,
                // If the run ended early, the connection may be the reason.
                UpdateState::Failed if run.stage == UpdateRunStage::Done => 1,
                _ => continue,
            };
            *bad.entry((item.kind, item.name.as_str(), item.to.as_str()))
                .or_default() += times;
        }
    }
    bad
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::OffsetDateTime;
    use wpkeep_core::{
        contracts::{RunId, SiteId},
        operations::LeftOut,
    };

    use super::*;
    use crate::views::UpdatedBy;

    fn chosen(settings: &UpdateSettings, newest: &str, past: &[UpdateRunView]) -> Vec<String> {
        let info = serde_json::from_value(json!({
            "wordpress_version": "7.0", "wordpress_update": newest,
            "wordpress_small_update": "7.0.2",
            "php_version": "8", "php_source": "website", "multisite": false
        }));
        let plugin = |file: &str, update| json!({ "file": file, "name": file, "version": "1", "active": true, "update": update });
        let plugins: Vec<Plugin> = serde_json::from_value(json!([
            plugin("shop", json!("2")),
            plugin("forms", json!("2")),
            plugin("new", json!(null)),
        ]))
        .unwrap();
        let themes: Vec<Theme> = serde_json::from_value(json!([
            { "folder": "shop", "name": "A", "version": "1", "state": "active", "update": "2" }
        ]))
        .unwrap();
        choose(settings, &info.unwrap(), &plugins, &themes, past)
            .into_iter()
            .map(|item| format!("{:?} {} {}", item.kind, item.name, item.to))
            .collect()
    }

    fn run(stage: UpdateRunStage, state: UpdateState) -> UpdateRunView {
        UpdateRunView {
            id: RunId::random(),
            site: SiteId::random(),
            by: UpdatedBy::Schedule,
            started_at: OffsetDateTime::UNIX_EPOCH,
            ended_at: None,
            stage,
            items: vec![UpdateItem {
                kind: UpdateKind::Plugin,
                name: "shop".to_owned(),
                label: "Shop".to_owned(),
                from: "1".to_owned(),
                to: "2".to_owned(),
                state,
                message: None,
            }],
            problem: None,
        }
    }

    const SHOP: &str = "Plugin shop 2";

    #[test]
    fn only_what_the_settings_name_is_updated() {
        let usual = UpdateSettings::default();
        let all = [SHOP, "Plugin forms 2", "Theme shop 2", "Wordpress  7.0.2"];
        assert_eq!(chosen(&usual, "7.1", &[]), all);
        let every = UpdateSettings {
            plugins: false,
            wordpress: WordpressReleases::All,
            ..usual.clone()
        };
        assert_eq!(
            chosen(&every, "7.1", &[]),
            ["Theme shop 2", "Wordpress  7.1"]
        );
        let few = UpdateSettings {
            themes: false,
            wordpress: WordpressReleases::None,
            never: vec![LeftOut {
                kind: UpdateKind::Plugin,
                name: "forms".to_owned(),
                label: "Forms".to_owned(),
            }],
            ..usual
        };
        assert_eq!(chosen(&few, "7.1", &[]), [SHOP]);
    }

    #[test]
    fn a_version_that_broke_a_site_or_keeps_failing_is_left_out() {
        use {UpdateRunStage as Stage, UpdateState as State};
        let is_tried = |past: &[UpdateRunView]| {
            chosen(&UpdateSettings::default(), "7.1", past).contains(&SHOP.to_owned())
        };
        let failed = || run(Stage::Done, State::Failed);
        assert!(!is_tried(&[run(Stage::Failed, State::PutBack)]));
        assert!(!is_tried(&[run(Stage::Failed, State::Unsure)]));
        assert!(is_tried(&[failed()]));
        assert!(!is_tried(&[failed(), failed()]));
        let offline = || run(Stage::Failed, State::Failed);
        assert!(is_tried(&[offline(), offline(), offline()]));
        let mut older = run(Stage::Failed, State::PutBack);
        older.items[0].to = "1.9".to_owned();
        assert!(is_tried(&[older, run(Stage::Done, State::Done)]));
    }
}
