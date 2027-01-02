//! Changes that Claude asks for. Each waits for the user's click in WPKeep.
//! Nothing that comes from Claude can give that click.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;
use wpkeep_core::{
    contracts::{Effect, Environment, ErrorCode, Operation, OperationId, SiteId, WpKeepError},
    operations::{
        PluginsActivate, PluginsActivateInput, PluginsDeactivate, PluginsDeactivateInput,
        ThemeState, ThemesActivate, ThemesActivateInput, UpdateKind,
    },
};
use wpkeep_infra::{ClaudeAccess, StartedBy};

use super::{
    Claude, Refusal, no_site, own_data, read,
    text::plain,
    tools::{Asked, SiteFacts},
    why,
};
use crate::views::{ClaudeRequestView, UpdateItem, UpdateState};

pub const UPDATE: &str = "ask_to_update";
pub const SWITCH_PLUGINS: &str = "ask_to_switch_plugins";
pub const SWITCH_THEME: &str = "ask_to_switch_theme";
pub const BACK_UP: &str = "ask_to_back_up";
pub const CHECK: &str = "check_request";

/// The user may have forgotten an older one, and the site may have changed.
const EXPIRES_AFTER: Duration = Duration::from_secs(5 * 60);
/// More would only teach the user to click without reading.
const MOST_WAITING: usize = 3;
const MOST_AT_ONCE: usize = 50;
/// So that Claude can still ask how the last ones went.
const REMEMBERED: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    Waiting,
    Denied,
    Expired,
    Working,
    Done,
    /// It didn't work, or only in part.
    Failed,
}

/// Exactly what happens after the click.
#[derive(Clone, Debug)]
enum Change {
    Update(Vec<UpdateItem>),
    Run(OperationId, Value),
    BackUp,
}

#[derive(Clone, Debug)]
pub struct Request {
    id: Uuid,
    site: SiteId,
    site_name: String,
    is_live: bool,
    title: String,
    details: Vec<String>,
    change: Change,
    asked_at: OffsetDateTime,
    state: RequestState,
    /// For Claude and the user, so it never repeats what a server said.
    result: Option<Value>,
    /// Its line in the history.
    line: i64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Plugin,
    Theme,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wanted {
    kind: Kind,
    id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    site_id: SiteId,
    updates: Vec<Wanted>,
}

impl Asked for Update {
    const NEEDS: &'static str =
        "site_id, and updates: a list of 1 to 50 objects with kind (plugin or theme) and id";
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SwitchPlugins {
    site_id: SiteId,
    plugins: Vec<String>,
    active: bool,
}

impl Asked for SwitchPlugins {
    const NEEDS: &'static str =
        "site_id, plugins: a list of 1 to 50 ids from get_site, and active (true or false)";
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SwitchTheme {
    site_id: SiteId,
    theme: String,
}

impl Asked for SwitchTheme {
    const NEEDS: &'static str = "site_id, and theme, which is an id from get_site";
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BackUp {
    site_id: SiteId,
}

impl Asked for BackUp {
    const NEEDS: &'static str = "site_id, which is the id of a site from list_sites";
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    request_id: Uuid,
}

impl Asked for Check {
    const NEEDS: &'static str = "request_id, which an ask_to tool gave";
}

/// A title, what it is about, and what happens after the click.
type Planned = (String, Vec<String>, Change);

impl Request {
    fn state(&self) -> RequestState {
        let age = OffsetDateTime::now_utc() - self.asked_at;
        if self.state == RequestState::Waiting && age >= EXPIRES_AFTER {
            RequestState::Expired
        } else {
            self.state
        }
    }

    fn view(&self) -> ClaudeRequestView {
        ClaudeRequestView {
            id: self.id,
            site_name: self.site_name.clone(),
            is_live: self.is_live,
            title: self.title.clone(),
            details: self.details.clone(),
            state: self.state(),
            problem: self
                .result
                .as_ref()
                .and_then(|result| result["problem"].as_str())
                .map(str::to_owned),
            expires_at: self.asked_at + EXPIRES_AFTER,
        }
    }

    fn for_claude(&self) -> Value {
        let state = self.state();
        let meaning = match state {
            RequestState::Waiting => {
                "Nothing has changed yet. The user has to click Allow in WPKeep within five minutes. Tell them so, and use check_request after they say that they did."
            }
            RequestState::Denied => {
                "The user didn't allow it, and nothing changed. Don't ask again unless the user wants it."
            }
            RequestState::Expired => {
                "The user didn't answer in time, and nothing changed. Ask again only if the user wants it."
            }
            RequestState::Working => {
                "The user allowed it and WPKeep is working on it. Check again in a minute."
            }
            RequestState::Done => "It is done.",
            RequestState::Failed => {
                "It didn't go as planned. Tell the user to look at the site in WPKeep."
            }
        };
        json!({
            "request_id": self.id,
            "site": plain(&self.site_name),
            "change": self.title,
            "details": self.details,
            "state": state,
            "meaning": meaning,
            "result": self.result,
        })
    }
}

impl Claude {
    /// The requests that the user can still see something about, the oldest
    /// first.
    pub(super) fn request_views(&self) -> Vec<ClaudeRequestView> {
        self.requests().iter().map(Request::view).collect()
    }

    /// Takes a request from Claude. Changes nothing.
    pub(super) async fn take_request(
        &self,
        tool: &str,
        arguments: Value,
        facts: &[SiteFacts],
    ) -> Result<(Value, Uuid), Refusal> {
        let find = |site: SiteId| {
            facts
                .iter()
                .find(|one| one.id() == site)
                .ok_or_else(no_site)
        };
        let (site, (title, details, change)) = match tool {
            UPDATE => {
                let asked: Update = read(arguments)?;
                let site = find(asked.site_id)?;
                (site, plan_updates(site, &asked.updates)?)
            }
            SWITCH_PLUGINS => {
                let asked: SwitchPlugins = read(arguments)?;
                let site = find(asked.site_id)?;
                (site, plan_plugins(site, &asked.plugins, asked.active)?)
            }
            SWITCH_THEME => {
                let asked: SwitchTheme = read(arguments)?;
                let site = find(asked.site_id)?;
                (site, plan_theme(site, &asked.theme)?)
            }
            _ => {
                let asked: BackUp = read(arguments)?;
                let site = find(asked.site_id)?;
                (
                    site,
                    ("Make a backup".to_owned(), Vec::new(), Change::BackUp),
                )
            }
        };
        if site.site.paused {
            return Err("The user paused this site in WPKeep, so nothing can change there.".into());
        }
        let request = Request {
            id: Uuid::new_v4(),
            site: site.id(),
            site_name: site.site.name.clone(),
            is_live: site.site.environment == Environment::Production,
            title,
            details,
            change,
            asked_at: OffsetDateTime::now_utc(),
            state: RequestState::Waiting,
            result: None,
            line: 0,
        };
        let mut requests = self.requests();
        let waiting = |one: &&Request| one.state() == RequestState::Waiting;
        if requests.iter().filter(waiting).count() >= MOST_WAITING {
            return Err("Three requests already wait for the user in WPKeep. They have to answer those first.".into());
        }
        if requests.len() >= REMEMBERED {
            let over = requests.iter().position(|one| {
                !matches!(one.state(), RequestState::Waiting | RequestState::Working)
            });
            match over {
                Some(at) => drop(requests.remove(at)),
                None => return Err("WPKeep is still busy with earlier requests.".into()),
            }
        }
        let answer = (request.for_claude(), request.id);
        requests.push(request);
        Ok(answer)
    }

    pub(super) fn check_request(
        &self,
        arguments: Value,
        facts: &[SiteFacts],
    ) -> Result<Value, Refusal> {
        let asked: Check = read(arguments)?;
        self.requests()
            .iter()
            .find(|one| {
                one.id == asked.request_id && facts.iter().any(|fact| fact.id() == one.site)
            })
            .map(Request::for_claude)
            .ok_or_else(|| {
                "WPKeep doesn't know this request. It forgets them when it closes.".into()
            })
    }

    /// What the history says about a request.
    pub(super) fn describe(&self, id: Uuid) -> Option<String> {
        let requests = self.requests();
        let request = requests.iter().find(|one| one.id == id)?;
        let details = request.details.join(", ");
        Some(if details.is_empty() {
            request.title.clone()
        } else {
            format!("{}: {details}", request.title)
        })
    }

    pub(super) fn set_line(&self, id: Uuid, line: i64) {
        self.change_request(id, |one| one.line = line);
    }

    /// A request that the history doesn't have must not be allowed.
    pub(super) fn forget_request(&self, id: Uuid) {
        self.requests().retain(|one| one.id != id);
    }

    /// Requests for sites that Claude may not see any more.
    pub(super) fn drop_requests(&self, access: &ClaudeAccess) {
        for request in self.requests().iter_mut() {
            if request.state == RequestState::Waiting && !access.allows(request.site) {
                request.state = RequestState::Denied;
            }
        }
    }

    /// The user's click. Only the window can call this.
    pub async fn decide(
        self: &std::sync::Arc<Self>,
        id: Uuid,
        is_allowed: bool,
    ) -> Result<(), WpKeepError> {
        let access = self.access().await?;
        let request = {
            let mut requests = self.requests();
            let found = requests.iter_mut().find(|one| {
                one.id == id
                    && one.state() == RequestState::Waiting
                    && (!is_allowed || access.allows(one.site))
            });
            let request = found.ok_or_else(|| {
                WpKeepError::harmless(
                    ErrorCode::InvalidInput,
                    "This request isn't valid any more, so nothing changed.",
                )
            })?;
            request.state = if is_allowed {
                RequestState::Working
            } else {
                RequestState::Denied
            };
            request.clone()
        };
        let outcome = if is_allowed { "allowed" } else { "denied" };
        self.note(&request, outcome).await;
        if is_allowed {
            let claude = self.clone();
            tokio::spawn(async move { claude.carry_out(request).await });
        }
        Ok(())
    }

    async fn carry_out(&self, request: Request) {
        let was_open = !self
            .backend
            .connections
            .open_sessions(request.site)
            .is_empty();
        let (is_done, result) = self.change(request.site, request.change.clone()).await;
        if !was_open {
            self.backend.connections.disconnect(request.site);
        }
        self.change_request(request.id, |one| {
            one.state = if is_done {
                RequestState::Done
            } else {
                RequestState::Failed
            };
            one.result = Some(result);
        });
        self.note(&request, if is_done { "done" } else { "failed" })
            .await;
    }

    async fn change(&self, site: SiteId, change: Change) -> (bool, Value) {
        match change {
            Change::Update(items) => {
                let run = match self.backend.start_updates(site, items) {
                    Ok(()) => self.backend.updates.wait(site).await,
                    Err(error) => Err(error),
                };
                let run = match run {
                    Ok(run) => run,
                    Err(error) => return failed(&error),
                };
                let is_done = run.items.iter().all(|item| item.state == UpdateState::Done);
                let items: Vec<_> = run
                    .items
                    .iter()
                    .map(|item| json!({ "name": plain(&item.label), "state": item.state }))
                    .collect();
                let problem = (!is_done)
                    .then_some("Not every update worked. WPKeep shows what happened to each.");
                (is_done, json!({ "updates": items, "problem": problem }))
            }
            Change::BackUp => {
                let backup = match self.backend.start_backup(site, StartedBy::Hand).await {
                    Ok(id) => self.backend.backups.wait(id).await,
                    Err(error) => Err(error),
                };
                match backup {
                    Ok(()) => (true, json!({ "problem": null })),
                    Err(error) => failed(&error),
                }
            }
            Change::Run(operation, input) => {
                let run = async {
                    let confirmation = self.backend.confirm(site, &operation, input.clone())?;
                    let request = format!("claude-{}", Uuid::new_v4());
                    let outcome = self
                        .backend
                        .run(request, site, operation, input, Some(confirmation))
                        .await?;
                    outcome.result
                };
                if let Err(error) = run.await {
                    return failed(&error);
                }
                // Switching a plugin or theme can stop WordPress.
                if self.read_site(site).await.is_err() {
                    let problem = "It was switched, but WPKeep couldn't check the site after it.";
                    return (false, json!({ "problem": problem }));
                }
                let software = self.backend.software().await.unwrap_or_default();
                let works = software
                    .iter()
                    .any(|one| one.site == site && one.problem.is_none());
                let problem =
                    (!works).then_some("It was switched, and WordPress doesn't start since then.");
                (works, json!({ "problem": problem }))
            }
        }
    }

    async fn note(&self, request: &Request, outcome: &str) {
        let saved = self
            .backend
            .save_claude_outcome(request.line, outcome.to_owned());
        if saved.await.is_err() {
            tracing::error!("the history of Claude's requests could not be saved");
        }
        let _ = self.asked.send(());
    }

    fn change_request(&self, id: Uuid, change: impl FnOnce(&mut Request)) {
        if let Some(request) = self.requests().iter_mut().find(|one| one.id == id) {
            change(request);
        }
    }
}

fn failed(error: &WpKeepError) -> (bool, Value) {
    let problem = match error.effect {
        Effect::None => format!("Nothing changed. {}", why(error.code)),
        _ => "Nobody knows how it ended. The user has to look at the site in WPKeep.".to_owned(),
    };
    (false, json!({ "problem": problem }))
}

fn not_installed(id: &str) -> Refusal {
    Refusal(format!(
        "WPKeep doesn't know {} on this site. Use the ids from get_site, or read the site again.",
        plain(id)
    ))
}

/// Names come from the site, so the user also sees the id.
fn called(name: &str, id: &str) -> String {
    format!("{} ({})", plain(name), plain(id))
}

fn in_range<T: Asked>(length: usize) -> Result<(), Refusal> {
    if (1..=MOST_AT_ONCE).contains(&length) {
        Ok(())
    } else {
        Err(Refusal(format!("This tool needs {}.", T::NEEDS)))
    }
}

/// The versions come from what WPKeep knows, not from Claude. The site refuses
/// if it has others by now.
fn plan_updates(site: &SiteFacts, wanted: &[Wanted]) -> Result<Planned, Refusal> {
    in_range::<Update>(wanted.len())?;
    let mut items: Vec<UpdateItem> = Vec::new();
    for Wanted { kind, id } in wanted {
        let found = match kind {
            Kind::Plugin => site
                .plugins()
                .find(|one| one.file == *id)
                .map(|one| (UpdateKind::Plugin, &one.name, &one.version, &one.update)),
            Kind::Theme => site
                .themes()
                .find(|one| one.folder == *id)
                .map(|one| (UpdateKind::Theme, &one.name, &one.version, &one.update)),
        };
        let (kind, label, from, to) = found.ok_or_else(|| not_installed(id))?;
        let to = to.clone().ok_or_else(|| {
            Refusal(format!(
                "WPKeep knows no update for {} on this site.",
                plain(id)
            ))
        })?;
        if !items.iter().any(|one| one.kind == kind && one.name == *id) {
            items.push(UpdateItem {
                kind,
                name: id.clone(),
                label: label.clone(),
                from: from.clone(),
                to,
                state: UpdateState::Waiting,
                message: None,
            });
        }
    }
    items.sort_by_key(|item| item.kind);
    let details = items
        .iter()
        .map(|item| {
            let what = called(&item.label, &item.name);
            format!("{what}: {} to {}", plain(&item.from), plain(&item.to))
        })
        .collect();
    let title = match items.len() {
        1 => "Install an update".to_owned(),
        many => format!("Install {many} updates"),
    };
    Ok((title, details, Change::Update(items)))
}

fn plan_plugins(site: &SiteFacts, ids: &[String], active: bool) -> Result<Planned, Refusal> {
    in_range::<SwitchPlugins>(ids.len())?;
    let mut files: Vec<String> = Vec::new();
    let mut details = Vec::new();
    for id in ids {
        let plugin = site.plugins().find(|one| one.file == *id);
        let plugin = plugin.ok_or_else(|| not_installed(id))?;
        if plugin.active == active {
            let state = if active { "on" } else { "off" };
            return Err(Refusal(format!("{} is already {state}.", plain(id))));
        }
        if !files.contains(id) {
            files.push(id.clone());
            details.push(called(&plugin.name, id));
        }
    }
    let (title, operation, input) = if active {
        (
            "Switch plugins on",
            PluginsActivate::ID,
            serde_json::to_value(PluginsActivateInput { files }),
        )
    } else {
        (
            "Switch plugins off",
            PluginsDeactivate::ID,
            serde_json::to_value(PluginsDeactivateInput { files, all: false }),
        )
    };
    let input = input.map_err(|_| own_data())?;
    Ok((title.to_owned(), details, Change::Run(operation, input)))
}

fn plan_theme(site: &SiteFacts, id: &str) -> Result<Planned, Refusal> {
    let theme = site.themes().find(|one| one.folder == id);
    let theme = theme.ok_or_else(|| not_installed(id))?;
    let current = site.themes().find(|one| one.state == ThemeState::Active);
    let current =
        current.ok_or("WPKeep doesn't know which theme this site uses. Read the site again.")?;
    if current.folder == theme.folder {
        return Err(Refusal(format!("{} is already in use.", plain(id))));
    }
    let details = vec![
        called(&theme.name, &theme.folder),
        format!("instead of {}", called(&current.name, &current.folder)),
    ];
    let input = serde_json::to_value(ThemesActivateInput {
        folder: theme.folder.clone(),
        instead_of: current.folder.clone(),
    });
    let change = Change::Run(ThemesActivate::ID, input.map_err(|_| own_data())?);
    Ok(("Switch the theme".to_owned(), details, change))
}
