//! The terminal UI's model, following The Elm Architecture: [`message`] turns a key into a
//! [`Message`], [`App::update`] turns the current state and a message into the next state and an
//! [`Effect`], and [`super::view::draw`] draws a state. All three are free of I/O, so they are
//! tested directly; the event loop in the parent module performs the effects.

use std::iter;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::adapter::view::{DisplayRow, PrRef, RowKind, loading_row, report_rows};
use crate::domain::error::SourceError;
use crate::domain::model::{PrUrl, Project};
use crate::service::{ProjectReport, RunsReport};

/// The status line while fetching, before the progress.
pub const LOADING: &str = "Loading…";
/// The status line when the selected row has no pull request to open.
pub const NOT_A_PULL_REQUEST: &str = "This row is not a pull request";
/// The status line after the merge key, before the pull request.
pub const CONFIRM_MERGE: &str = "Press y to merge";
/// The status line after the close key, before the pull request.
pub const CONFIRM_CLOSE: &str = "Press y to close";
const SAFE_SCHEME: &str = "https://";

/// A change of the selected row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// One row up.
    Up,
    /// One row down.
    Down,
    /// The first row.
    First,
    /// The last row.
    Last,
}

/// What can be done to an open pull request from the terminal UI, each with its own column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Merge it with a merge commit (FR15).
    Merge,
    /// Close it without merging (FR16).
    Close,
}

impl Action {
    /// The status line while it waits for the confirmation, before the pull request.
    pub fn confirmation(self) -> &'static str {
        match self {
            Self::Merge => CONFIRM_MERGE,
            Self::Close => CONFIRM_CLOSE,
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Close => "close",
        }
    }

    fn running(self) -> &'static str {
        match self {
            Self::Merge => "Merging",
            Self::Close => "Closing",
        }
    }

    fn done(self) -> &'static str {
        match self {
            Self::Merge => "Merged",
            Self::Close => "Closed",
        }
    }

    /// The kind of a row once the action is done.
    fn done_kind(self) -> RowKind {
        match self {
            Self::Merge => RowKind::MergedPullRequest,
            Self::Close => RowKind::ClosedPullRequest,
        }
    }
}

/// Something that happened: a key press, the clock, or the result of an [`Effect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// Change the selected row.
    Move(Move),
    /// Open the selected pull request in the browser.
    OpenSelected,
    /// Ask to merge or close the selected pull request.
    Act(Action),
    /// Do what was just asked for.
    Confirm,
    /// A key with no function, which only cancels what was just asked for.
    Cancel,
    /// Fetch the pull requests again.
    Refresh,
    /// Leave the UI, after the merge or close in progress if there is one.
    Quit,
    /// Half a second passed while fetching: the light blinks (FR13).
    Tick,
    /// The project at this position of the list finished fetching (FR14).
    Fetched(usize, ProjectReport),
    /// The workflow runs of the project at this position of the list arrived.
    RunsFetched(usize, RunsReport),
    /// Every project finished fetching, pull requests and workflow runs.
    Finished,
    /// The browser was launched for this address, or could not be.
    Opened(PrUrl, Result<(), String>),
    /// The merge or close of this pull request finished, or failed.
    Acted(Action, PrRef, Result<(), SourceError>),
}

/// Work with side effects that the event loop must do after an update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Nothing: draw and wait for the next message.
    None,
    /// Fetch every project, sending [`Message::Fetched`] and [`Message::RunsFetched`] for each one
    /// and then [`Message::Finished`], and [`Message::Tick`] every half second meanwhile.
    Fetch,
    /// Launch the browser, then send [`Message::Opened`].
    Open(PrUrl),
    /// Merge or close the pull request on GitHub, then send [`Message::Acted`].
    Act(Action, PrRef),
    /// Restore the terminal and leave.
    Quit,
}

/// The light at the start of the status line (FR13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    /// Fetching, in the lit half of the blink.
    On,
    /// Fetching, in the dark half of the blink.
    Off,
    /// Idle, and every project succeeded.
    Done,
    /// Idle, and at least one project failed.
    Failed,
}

/// The checkbox of a pull request in an action's column: off while open, confirming after the
/// action's key, moving while GitHub does it, on once done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checkbox {
    /// Open: `[ ]` in gray.
    Off,
    /// Waiting for the confirmation: `[?]` in orange.
    Confirming,
    /// Being done: `[~]` in orange.
    Moving,
    /// Done: a tick.
    On,
}

/// What the status line reports.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    Loading,
    Summary,
    Opened(PrUrl),
    OpenFailed(String),
    NotAPullRequest,
    Unsafe(PrUrl),
    Acting(Action, PrRef),
    Acted(Action, PrRef),
    ActFailed(Action, PrRef, SourceError),
}

/// One project of the list: still waiting for its first report, or with its latest one.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Slot {
    Pending(Project),
    Done(ProjectReport),
}

/// A fetch in progress: how many projects have arrived, and the blink's half.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Progress {
    received: usize,
    lit: bool,
}

/// The terminal UI's state. Each update consumes it and returns the next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// One slot per project, in the order of the configuration.
    slots: Vec<Slot>,
    /// The rows of `slots`, computed when a slot changes instead of on every key and draw.
    rows: Vec<DisplayRow>,
    selected: Option<usize>,
    status: Status,
    fetch: Option<Progress>,
    /// The action and pull request asked for, waiting for the confirmation.
    confirming: Option<(Action, PrRef)>,
    /// The pull request being merged or closed. Only one at a time.
    acting: Option<(Action, PrRef)>,
    /// Whether to leave once the merge or close in progress is done.
    quitting: bool,
    /// The latest unfinished workflow runs of each project, in the order of the configuration:
    /// `None` until its first ones arrive. A refresh keeps them until the new ones arrive.
    runs: Vec<Option<RunsReport>>,
    /// The pull requests merged or closed in this session. Their rows stay, shown as merged or
    /// closed, until their project arrives from a fetch started afterwards.
    done: Vec<Done>,
}

/// A pull request merged or closed in this session.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Done {
    action: Action,
    pull_request: PrRef,
    /// Whether a fetch started after it was done. What that fetch lists is newer, so it wins: a
    /// pull request still listed was reopened. An older fetch may have read it still open.
    outdated: bool,
}

/// Maps a key press to a message. Unbound keys give [`Message::Cancel`].
pub fn message(key: KeyEvent) -> Message {
    match key.code {
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Message::Quit,
        KeyCode::Char('q') | KeyCode::Esc => Message::Quit,
        KeyCode::Char('r') => Message::Refresh,
        KeyCode::Enter | KeyCode::Char('o') => Message::OpenSelected,
        KeyCode::Char('m') => Message::Act(Action::Merge),
        KeyCode::Char('c') => Message::Act(Action::Close),
        KeyCode::Up | KeyCode::Char('k') => Message::Move(Move::Up),
        KeyCode::Down | KeyCode::Char('j') => Message::Move(Move::Down),
        KeyCode::Home | KeyCode::Char('g') => Message::Move(Move::First),
        KeyCode::End | KeyCode::Char('G') => Message::Move(Move::Last),
        KeyCode::Char('y') => Message::Confirm,
        _ => Message::Cancel,
    }
}

impl App {
    /// The state before the first fetch, with one loading row per project, and the fetch to
    /// start.
    pub fn new(projects: Vec<Project>) -> (Self, Effect) {
        let app = Self {
            slots: Vec::new(),
            rows: Vec::new(),
            selected: None,
            status: Status::Loading,
            fetch: None,
            confirming: None,
            acting: None,
            quitting: false,
            runs: vec![None; projects.len()],
            done: Vec::new(),
        };
        let slots = projects.into_iter().map(Slot::Pending).collect();
        (app.with_slots(slots).fetching(), Effect::Fetch)
    }

    /// The rows shown: one per pull request, or one per project without any, failed or loading.
    pub fn rows(&self) -> &[DisplayRow] {
        &self.rows
    }

    /// The latest workflow runs of each project that has them, in the order of the configuration.
    pub fn runs(&self) -> impl Iterator<Item = &RunsReport> {
        self.runs.iter().flatten()
    }

    /// Whether some project's first workflow runs have not arrived yet.
    pub fn runs_pending(&self) -> bool {
        self.runs.iter().any(Option::is_none)
    }

    /// The index of the selected row.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The checkbox of `row` in the column of `action`, or `None` when it is not a pull request
    /// or the other action was done to it.
    pub fn checkbox(&self, row: &DisplayRow, action: Action) -> Option<Checkbox> {
        let is = |pending: &Option<(Action, PrRef)>, url: &PrUrl| {
            pending.as_ref().is_some_and(|(pending, pull_request)| {
                *pending == action && &pull_request.url == url
            })
        };
        let url = row.url()?;
        match row.kind {
            RowKind::OpenPullRequest if is(&self.acting, url) => Some(Checkbox::Moving),
            RowKind::OpenPullRequest if is(&self.confirming, url) => Some(Checkbox::Confirming),
            RowKind::OpenPullRequest => Some(Checkbox::Off),
            RowKind::MergedPullRequest | RowKind::ClosedPullRequest => {
                (row.kind == action.done_kind()).then_some(Checkbox::On)
            }
            RowKind::NoPullRequests | RowKind::Failed | RowKind::Loading => None,
        }
    }

    /// The light at the start of the status line.
    pub fn light(&self) -> Light {
        match self.fetch {
            Some(Progress { lit: true, .. }) => Light::On,
            Some(Progress { lit: false, .. }) => Light::Off,
            None if self.reports().any(|report| report.outcome.is_err()) => Light::Failed,
            None => Light::Done,
        }
    }

    /// The status line's text.
    pub fn status(&self) -> String {
        if let Some((action, pull_request)) = &self.confirming {
            return format!("{} {pull_request}", action.confirmation());
        }
        if let (true, Some((action, pull_request))) = (self.quitting, &self.acting) {
            return format!("{} {pull_request}, then quitting…", action.running());
        }
        match &self.status {
            Status::Loading => format!(
                "{LOADING} {}/{}",
                self.fetch.map_or(0, |progress| progress.received),
                self.slots.len()
            ),
            Status::Summary => self.summary(),
            Status::Opened(url) => format!("Opened {url}"),
            Status::OpenFailed(error) => format!("Cannot open the browser: {error}"),
            Status::NotAPullRequest => NOT_A_PULL_REQUEST.to_owned(),
            Status::Unsafe(url) => format!("Not opening an address that is not https: {url}"),
            Status::Acting(action, pull_request) => format!("{} {pull_request}…", action.running()),
            Status::Acted(action, pull_request) => format!("{} {pull_request}", action.done()),
            // It may have been done, so it doesn't say that it could not.
            Status::ActFailed(action, pull_request, error @ SourceError::Unconfirmed) => {
                format!("{} {pull_request}: {error}", action.running())
            }
            Status::ActFailed(action, pull_request, error) => {
                format!("Cannot {} {pull_request}: {error}", action.verb())
            }
        }
    }

    /// The latest report of each project that has one, which decide the exit code.
    pub fn into_reports(self) -> Vec<ProjectReport> {
        self.slots
            .into_iter()
            .filter_map(|slot| match slot {
                Slot::Pending(_) => None,
                Slot::Done(report) => Some(report),
            })
            .collect()
    }

    /// Computes the next state for `message`, and the effect the event loop must perform.
    pub fn update(self, message: Message) -> (Self, Effect) {
        match message {
            // Leaving now would drop the request, sent or not, without telling its result.
            Message::Quit if self.acting.is_some() => (
                Self {
                    quitting: true,
                    ..self.unconfirmed()
                },
                Effect::None,
            ),
            Message::Quit => (self, Effect::Quit),
            // Any other key cancels a merge or close waiting for its confirmation.
            // A fetch in progress is not restarted.
            Message::Refresh if self.fetch.is_some() => (self.unconfirmed(), Effect::None),
            Message::Refresh => (self.unconfirmed().fetching(), Effect::Fetch),
            Message::Move(step) => (self.unconfirmed().moved(step), Effect::None),
            Message::OpenSelected => self.unconfirmed().open_selected(),
            Message::Cancel => (self.unconfirmed(), Effect::None),
            Message::Act(action) => (self.ask_selected(action), Effect::None),
            Message::Confirm => self.confirmed(),
            Message::Acted(action, pull_request, result) => {
                self.acted(action, pull_request, result)
            }
            Message::Tick => (self.ticked(), Effect::None),
            Message::Fetched(index, report) => (self.fetched(index, report), Effect::None),
            Message::RunsFetched(index, report) => (self.runs_fetched(index, report), Effect::None),
            Message::Finished => (self.finished(), Effect::None),
            Message::Opened(url, Ok(())) => (self.with_status(Status::Opened(url)), Effect::None),
            Message::Opened(_, Err(error)) => {
                (self.with_status(Status::OpenFailed(error)), Effect::None)
            }
        }
    }

    fn reports(&self) -> impl Iterator<Item = &ProjectReport> {
        self.slots.iter().filter_map(|slot| match slot {
            Slot::Pending(_) => None,
            Slot::Done(report) => Some(report),
        })
    }

    fn unconfirmed(self) -> Self {
        Self {
            confirming: None,
            ..self
        }
    }

    fn with_status(self, status: Status) -> Self {
        Self { status, ..self }
    }

    fn fetching(self) -> Self {
        Self {
            fetch: Some(Progress {
                received: 0,
                lit: true,
            }),
            status: Status::Loading,
            done: self
                .done
                .into_iter()
                .map(|done| Done {
                    outdated: true,
                    ..done
                })
                .collect(),
            ..self
        }
    }

    fn ticked(self) -> Self {
        let fetch = self.fetch.map(|progress| Progress {
            lit: !progress.lit,
            ..progress
        });
        Self { fetch, ..self }
    }

    fn fetched(self, index: usize, report: ProjectReport) -> Self {
        let fetch = self.fetch.map(|progress| Progress {
            received: progress.received + 1,
            ..progress
        });
        // A failed fetch says nothing about the pull requests, so it drops no mark.
        let listed = report.outcome.is_ok();
        let done = self
            .done
            .into_iter()
            .filter(|done| {
                !(listed && done.outdated && done.pull_request.project == report.project)
            })
            .collect();
        Self {
            fetch,
            done,
            ..self
        }
        .map_slots(|slots| replace_at(slots, index, Slot::Done(report)))
    }

    /// Replaces the slots with `change(slots)` and recomputes the rows.
    fn map_slots(self, change: impl FnOnce(Vec<Slot>) -> Vec<Slot>) -> Self {
        let slots = change(self.slots);
        // `with_slots` reads the old rows and selection to keep the selection in place.
        Self {
            slots: Vec::new(),
            ..self
        }
        .with_slots(slots)
    }

    fn runs_fetched(self, index: usize, report: RunsReport) -> Self {
        Self {
            runs: replace_at(self.runs, index, Some(report)),
            ..self
        }
    }

    /// Ends the fetch. The summary only replaces its progress: what else happened meanwhile, such
    /// as a merge that failed, stays for the user to read.
    fn finished(self) -> Self {
        let status = if self.status == Status::Loading {
            Status::Summary
        } else {
            self.status
        };
        Self {
            fetch: None,
            status,
            ..self
        }
    }

    /// Replaces the slots and their rows, with the pull requests merged or closed in this session
    /// shown that way. The selection stays on the same pull request when it is still there, and
    /// otherwise on the same line when it still exists.
    fn with_slots(self, slots: Vec<Slot>) -> Self {
        let rows: Vec<DisplayRow> = slots
            .iter()
            .flat_map(|slot| match slot {
                Slot::Pending(project) => vec![loading_row(project)],
                Slot::Done(report) => report_rows(report),
            })
            .map(|row| {
                let done = row.url().and_then(|url| {
                    self.done
                        .iter()
                        .find(|done| done.pull_request.url == *url)
                        .map(|done| done.action)
                });
                match done {
                    Some(Action::Merge) => row.merged(),
                    Some(Action::Close) => row.closed(),
                    None => row,
                }
            })
            .collect();
        let same_pull_request = self
            .selected
            .and_then(|index| self.rows.get(index))
            .and_then(DisplayRow::url)
            .and_then(|url| rows.iter().position(|row| row.url() == Some(url)));
        let selected = same_pull_request.or_else(|| clamp(self.selected.unwrap_or(0), rows.len()));
        Self {
            slots,
            rows,
            selected,
            ..self
        }
    }

    fn moved(self, step: Move) -> Self {
        let current = self.selected.unwrap_or(0);
        let target = match step {
            Move::Up => current.saturating_sub(1),
            Move::Down => current.saturating_add(1),
            Move::First => 0,
            Move::Last => usize::MAX,
        };
        let selected = clamp(target, self.rows.len());
        Self { selected, ..self }
    }

    fn selected_row(&self) -> Option<&DisplayRow> {
        self.selected.and_then(|index| self.rows.get(index))
    }

    fn open_selected(self) -> (Self, Effect) {
        let url = self.selected_row().and_then(DisplayRow::url).cloned();
        match url {
            // The address comes from the API, so only web pages are handed to the system opener.
            Some(url) if url.as_str().starts_with(SAFE_SCHEME) => (self, Effect::Open(url)),
            Some(url) => (self.with_status(Status::Unsafe(url)), Effect::None),
            None => (self.with_status(Status::NotAPullRequest), Effect::None),
        }
    }

    /// Asks for the confirmation of `action` on the selected pull request. Ignored while another
    /// action runs or when one was done. Asking again changes nothing: a key held down repeats,
    /// so the key that asks must never be the one that confirms.
    fn ask_selected(self, action: Action) -> Self {
        let selected = self.selected_row().and_then(|row| row.pull_request.clone());
        match selected {
            None => self.unconfirmed().with_status(Status::NotAPullRequest),
            Some(pull_request)
                if self.acting.is_some()
                    || self
                        .done
                        .iter()
                        .any(|done| done.pull_request.url == pull_request.url) =>
            {
                self.unconfirmed()
            }
            Some(pull_request) => Self {
                confirming: Some((action, pull_request)),
                ..self
            },
        }
    }

    /// Does what was asked for, on the pull request that the status line names. Without anything
    /// asked for, it changes nothing.
    fn confirmed(self) -> (Self, Effect) {
        match self.confirming.clone() {
            None => (self, Effect::None),
            Some((action, pull_request)) => (
                Self {
                    acting: Some((action, pull_request.clone())),
                    ..self.unconfirmed()
                }
                .with_status(Status::Acting(action, pull_request.clone())),
                Effect::Act(action, pull_request),
            ),
        }
    }

    /// Ends the merge or close in progress. If the user asked to quit meanwhile, a success leaves,
    /// and a failure stays to show why.
    fn acted(
        self,
        action: Action,
        pull_request: PrRef,
        result: Result<(), SourceError>,
    ) -> (Self, Effect) {
        let effect = if self.quitting && result.is_ok() {
            Effect::Quit
        } else {
            Effect::None
        };
        let app = Self {
            acting: None,
            quitting: false,
            ..self
        };
        let app = match result {
            Ok(()) => Self {
                done: app
                    .done
                    .iter()
                    .cloned()
                    .chain([Done {
                        action,
                        pull_request: pull_request.clone(),
                        outdated: false,
                    }])
                    .collect(),
                ..app
            }
            .map_slots(|slots| slots)
            .with_status(Status::Acted(action, pull_request)),
            Err(error) => app.with_status(Status::ActFailed(action, pull_request, error)),
        };
        (app, effect)
    }
}

/// `items` with the one at `index` replaced by `item`, which is moved rather than cloned: it is
/// the only `Some` in the sequence zipped with them. An `index` past the end changes nothing.
fn replace_at<T>(items: Vec<T>, index: usize, item: T) -> Vec<T> {
    let replacements = iter::repeat_with(|| None)
        .take(index)
        .chain(iter::once(Some(item)))
        .chain(iter::repeat_with(|| None));
    items
        .into_iter()
        .zip(replacements)
        .map(|(old, replacement)| replacement.unwrap_or(old))
        .collect()
}

/// The index `index` limited to the last of `len` rows, or `None` when there are no rows.
fn clamp(index: usize, len: usize) -> Option<usize> {
    len.checked_sub(1).map(|last| index.min(last))
}

impl App {
    /// Counts projects and failures over the reports, and open pull requests over the rows, where
    /// a merged or closed one is no longer open.
    fn summary(&self) -> String {
        let (projects, failures) = self.reports().fold((0, 0), |(projects, failures), report| {
            (
                projects + 1,
                failures + usize::from(report.outcome.is_err()),
            )
        });
        let open = self
            .rows
            .iter()
            .filter(|row| row.kind == RowKind::OpenPullRequest)
            .count();
        [
            Some(format!("{open} open pull requests in {projects} projects")),
            (failures > 0).then(|| format!("{failures} failed")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
    }
}

#[cfg(test)]
pub mod fixtures {
    use super::*;
    use crate::adapter::view::fixtures::{pull_request, report};
    use crate::domain::error::SourceError;
    use crate::domain::model::PrState;

    pub use crate::adapter::view::fixtures::FIRST_URL;

    pub fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    pub fn url(text: &str) -> PrUrl {
        PrUrl::from(text.to_owned())
    }

    /// Rows: 0 = a/b PR #1, 1 = a/b PR #2 (http), 2 = c/d without PRs, 3 = e/f failed.
    pub fn reports() -> Vec<ProjectReport> {
        vec![
            report(
                "a/b",
                Ok(vec![
                    pull_request(1, PrState::Open, FIRST_URL),
                    pull_request(2, PrState::Open, "http://github.com/a/b/pull/2"),
                ]),
            ),
            report("c/d", Ok(vec![])),
            report("e/f", Err(SourceError::NotFound)),
        ]
    }

    /// The messages of a fetch that brings `reports`, in order, and finishes.
    pub fn fetch_of(reports: Vec<ProjectReport>) -> Vec<Message> {
        reports
            .into_iter()
            .enumerate()
            .map(|(index, report)| Message::Fetched(index, report))
            .chain([Message::Finished])
            .collect()
    }

    /// The messages of a refresh that brings `reports`, in order, and finishes.
    pub fn refresh_of(reports: Vec<ProjectReport>) -> Vec<Message> {
        iter::once(Message::Refresh)
            .chain(fetch_of(reports))
            .collect()
    }

    /// Applies `messages` in order, returning the final state and the last effect.
    pub fn run(app: App, messages: impl IntoIterator<Item = Message>) -> (App, Effect) {
        messages
            .into_iter()
            .fold((app, Effect::None), |(app, _), message| app.update(message))
    }

    /// The first fetch of the projects of `reports`, before any of them arrives.
    pub fn loading_of(reports: &[ProjectReport]) -> App {
        App::new(
            reports
                .iter()
                .map(|report| report.project.clone())
                .collect(),
        )
        .0
    }

    /// The first fetch of the projects of [`reports`], before any of them arrives.
    pub fn loading() -> App {
        loading_of(&reports())
    }

    /// Every one of `reports` fetched.
    pub fn loaded_with(reports: Vec<ProjectReport>) -> App {
        run(loading_of(&reports), fetch_of(reports)).0
    }

    /// Every one of [`reports`] fetched.
    pub fn loaded() -> App {
        loaded_with(reports())
    }

    /// The pull request of the first row of [`loaded`], `a/b` #1.
    pub fn first_pull_request() -> PrRef {
        loaded().rows()[0].pull_request.clone().unwrap()
    }

    /// [`loaded`] after merging its first pull request.
    /// [`loaded`] after closing a/b PR #1.
    pub fn closed() -> App {
        run(
            loaded(),
            [
                Message::Act(Action::Close),
                Message::Confirm,
                Message::Acted(Action::Close, first_pull_request(), Ok(())),
            ],
        )
        .0
    }

    pub fn merged() -> App {
        run(
            loaded(),
            [
                Message::Act(Action::Merge),
                Message::Confirm,
                Message::Acted(Action::Merge, first_pull_request(), Ok(())),
            ],
        )
        .0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::fixtures::{
        FIRST_URL, closed, fetch_of, first_pull_request, key, loaded, loaded_with, loading, merged,
        refresh_of, reports, run, url,
    };
    use crate::adapter::view::fixtures::{pull_request, report};
    use crate::adapter::view::{RowKind, rows};
    use crate::domain::model::PrState;

    fn moves(steps: impl IntoIterator<Item = Move>) -> App {
        run(loaded(), steps.into_iter().map(Message::Move)).0
    }

    fn kinds(app: &App) -> Vec<RowKind> {
        app.rows().iter().map(|row| row.kind).collect()
    }

    #[test]
    fn keys_map_to_messages() {
        [
            (key(KeyCode::Char('q')), Message::Quit),
            (key(KeyCode::Esc), Message::Quit),
            (
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                Message::Quit,
            ),
            (key(KeyCode::Char('x')), Message::Cancel),
            (key(KeyCode::Char(' ')), Message::Cancel),
            (key(KeyCode::Char('y')), Message::Confirm),
            (key(KeyCode::Char('r')), Message::Refresh),
            (key(KeyCode::Enter), Message::OpenSelected),
            (key(KeyCode::Char('o')), Message::OpenSelected),
            (key(KeyCode::Char('m')), Message::Act(Action::Merge)),
            (key(KeyCode::Char('c')), Message::Act(Action::Close)),
            (key(KeyCode::Up), Message::Move(Move::Up)),
            (key(KeyCode::Char('j')), Message::Move(Move::Down)),
            (key(KeyCode::Home), Message::Move(Move::First)),
            (key(KeyCode::Char('G')), Message::Move(Move::Last)),
            (key(KeyCode::Tab), Message::Cancel),
        ]
        .into_iter()
        .for_each(|(key, expected)| assert_eq!(message(key), expected, "key: {key:?}"));
    }

    /// The only place that spells out the status texts; other tests use the constants.
    #[test]
    fn status_texts_are_fixed() {
        assert_eq!(LOADING, "Loading…");
        assert_eq!(NOT_A_PULL_REQUEST, "This row is not a pull request");
        assert_eq!(CONFIRM_MERGE, "Press y to merge");
        assert_eq!(CONFIRM_CLOSE, "Press y to close");
    }

    #[test]
    fn starts_fetching_with_one_loading_row_per_project() {
        let projects = reports().into_iter().map(|report| report.project).collect();
        let (app, effect) = App::new(projects);
        assert_eq!(effect, Effect::Fetch);
        assert_eq!(kinds(&app), [RowKind::Loading; 3]);
        assert_eq!(app.selected(), Some(0));
        assert_eq!(app.status(), format!("{LOADING} 0/3"));
        assert_eq!(app.light(), Light::On);
    }

    #[test]
    fn each_project_replaces_its_loading_row_as_it_arrives() {
        let failed = reports().remove(2);
        let app = loading().update(Message::Fetched(2, failed)).0;
        assert_eq!(
            kinds(&app),
            [RowKind::Loading, RowKind::Loading, RowKind::Failed]
        );
        assert_eq!(app.status(), format!("{LOADING} 1/3"));
        assert_eq!(app.light(), Light::On);
    }

    #[test]
    fn a_finished_fetch_shows_every_row_and_summarizes() {
        let app = loaded();
        assert_eq!(app.rows(), rows(&reports()));
        assert_eq!(app.selected(), Some(0));
        assert_eq!(app.status(), "2 open pull requests in 3 projects, 1 failed");
    }

    #[test]
    fn summary_omits_failures_when_there_are_none() {
        let app = loaded_with(vec![report("c/d", Ok(vec![]))]);
        assert_eq!(app.status(), "0 open pull requests in 1 projects");
    }

    #[test]
    fn the_light_blinks_while_fetching_and_then_shows_the_result() {
        let blinking = run(loading(), [Message::Tick]).0;
        assert_eq!(blinking.light(), Light::Off);
        assert_eq!(run(blinking, [Message::Tick]).0.light(), Light::On);
        assert_eq!(loaded().light(), Light::Failed);
        let succeeded = loaded_with(vec![report("c/d", Ok(vec![]))]);
        assert_eq!(succeeded.light(), Light::Done);
        assert_eq!(run(succeeded, [Message::Tick]).0.light(), Light::Done);
    }

    #[test]
    fn refresh_keeps_the_rows_until_each_project_arrives_again() {
        let (app, effect) = loaded().update(Message::Refresh);
        assert_eq!(effect, Effect::Fetch);
        assert_eq!(app.rows(), rows(&reports()));
        assert_eq!(app.status(), format!("{LOADING} 0/3"));
        assert_eq!(app.light(), Light::On);
        let app = app.update(Message::Fetched(1, report("c/d", Ok(vec![])))).0;
        assert_eq!(app.status(), format!("{LOADING} 1/3"));
    }

    #[test]
    fn refresh_while_fetching_does_nothing() {
        let app = loading();
        assert_eq!(app.clone().update(Message::Refresh), (app, Effect::None));
    }

    #[test]
    fn into_reports_returns_the_projects_that_arrived() {
        let first = reports().remove(0);
        let app = loading().update(Message::Fetched(0, first.clone())).0;
        assert_eq!(app.into_reports(), [first]);
        assert_eq!(loaded().into_reports(), reports());
    }

    #[test]
    fn movement_stays_within_the_rows() {
        assert_eq!(moves([Move::Up]).selected(), Some(0));
        assert_eq!(moves([Move::Last]).selected(), Some(3));
        assert_eq!(moves([Move::Last, Move::Down]).selected(), Some(3));
        assert_eq!(moves([Move::Last, Move::Up]).selected(), Some(2));
        assert_eq!(moves([Move::Last, Move::First]).selected(), Some(0));
    }

    #[test]
    fn without_projects_nothing_is_selected() {
        let (app, effect) = run(App::new(vec![]).0, fetch_of(vec![]));
        assert_eq!(effect, Effect::None);
        assert_eq!(app.selected(), None);
        assert_eq!(app.status(), "0 open pull requests in 0 projects");
        let (app, effect) = app.update(Message::Move(Move::Down));
        assert_eq!(app.selected(), None);
        assert_eq!(effect, Effect::None);
        assert_eq!(app.update(Message::OpenSelected).1, Effect::None);
    }

    #[test]
    fn opening_a_pull_request_asks_for_the_browser() {
        let (_, effect) = loaded().update(Message::OpenSelected);
        assert_eq!(effect, Effect::Open(url(FIRST_URL)));
    }

    #[test]
    fn addresses_that_are_not_https_are_refused() {
        let (app, effect) = moves([Move::Down]).update(Message::OpenSelected);
        assert_eq!(effect, Effect::None);
        assert!(app.status().starts_with("Not opening"));
    }

    #[test]
    fn other_rows_cannot_be_opened() {
        let (app, effect) = moves([Move::Last]).update(Message::OpenSelected);
        assert_eq!(effect, Effect::None);
        assert_eq!(app.status(), NOT_A_PULL_REQUEST);
    }

    #[test]
    fn quit_asks_to_leave() {
        assert_eq!(loaded().update(Message::Quit).1, Effect::Quit);
        assert_eq!(loading().update(Message::Quit).1, Effect::Quit);
    }

    #[test]
    fn quitting_waits_for_the_action_in_progress_and_stays_if_it_fails() {
        let (waiting, effect) = run(
            loaded(),
            [
                Message::Act(Action::Merge),
                Message::Confirm,
                Message::Quit,
                Message::Quit,
            ],
        );
        assert_eq!(effect, Effect::None);
        assert_eq!(waiting.status(), "Merging a/b#1, then quitting…");

        let acted = |result| Message::Acted(Action::Merge, first_pull_request(), result);
        let (_, effect) = waiting.clone().update(acted(Ok(())));
        assert_eq!(effect, Effect::Quit);

        let (failed, effect) = waiting.update(acted(Err(SourceError::NotMergeable)));
        assert_eq!(effect, Effect::None);
        assert_eq!(failed.status(), "Cannot merge a/b#1: not mergeable");
        assert_eq!(failed.update(Message::Quit).1, Effect::Quit);
    }

    #[test]
    fn the_selection_follows_its_pull_request_or_keeps_its_line() {
        let second = "http://github.com/a/b/pull/2";
        let refreshed = |numbers: &[u64]| {
            Message::Fetched(
                0,
                report(
                    "a/b",
                    Ok(numbers
                        .iter()
                        .map(|&number| match number {
                            2 => pull_request(2, PrState::Open, second),
                            number => pull_request(
                                number,
                                PrState::Open,
                                &format!("https://github.com/a/b/pull/{number}"),
                            ),
                        })
                        .collect()),
                ),
            )
        };
        let on_second = run(moves([Move::Down]), [Message::Refresh]).0;

        let moved_down = run(on_second.clone(), [refreshed(&[3, 1, 2])]).0;
        assert_eq!(moved_down.selected(), Some(2));
        assert_eq!(moved_down.rows()[2].url(), Some(&url(second)));

        let gone = run(on_second, [refreshed(&[1])]).0;
        assert_eq!(gone.selected(), Some(1));
        assert_eq!(gone.rows()[1].kind, RowKind::NoPullRequests);
    }

    #[test]
    fn open_results_are_shown() {
        let opened = loaded().update(Message::Opened(url(FIRST_URL), Ok(()))).0;
        assert_eq!(opened.status(), format!("Opened {FIRST_URL}"));
        let failed = loaded()
            .update(Message::Opened(
                url(FIRST_URL),
                Err("no browser".to_owned()),
            ))
            .0;
        assert_eq!(failed.status(), "Cannot open the browser: no browser");
    }

    fn first_switch(app: &App) -> Option<Checkbox> {
        app.checkbox(&app.rows()[0], Action::Merge)
    }

    #[test]
    fn merging_asks_for_confirmation_first() {
        let (app, effect) = loaded().update(Message::Act(Action::Merge));
        assert_eq!(effect, Effect::None);
        assert_eq!(app.status(), format!("{CONFIRM_MERGE} a/b#1"));
        assert_eq!(first_switch(&app), Some(Checkbox::Confirming));
        assert_eq!(
            app.checkbox(&app.rows()[1], Action::Merge),
            Some(Checkbox::Off),
            "only the pull request being confirmed asks"
        );

        let (app, effect) = app.update(Message::Confirm);
        assert_eq!(effect, Effect::Act(Action::Merge, first_pull_request()));
        assert_eq!(app.status(), "Merging a/b#1…");
        assert_eq!(first_switch(&app), Some(Checkbox::Moving));
    }

    #[test]
    fn another_key_cancels_the_confirmation() {
        [
            Message::Move(Move::Up),
            Message::Refresh,
            Message::OpenSelected,
            Message::Cancel,
        ]
        .into_iter()
        .for_each(|other| {
            let cancelled = run(loaded(), [Message::Act(Action::Merge), other.clone()]).0;
            assert!(!cancelled.status().starts_with(CONFIRM_MERGE), "{other:?}");
            assert_eq!(first_switch(&cancelled), Some(Checkbox::Off), "{other:?}");
            assert_eq!(
                cancelled.clone().update(Message::Confirm).1,
                Effect::None,
                "nothing left to confirm after {other:?}"
            );
            let (app, effect) = cancelled.update(Message::Act(Action::Merge));
            assert_eq!(effect, Effect::None, "{other:?}");
            assert!(app.status().starts_with(CONFIRM_MERGE), "{other:?}");
        });
    }

    #[test]
    fn clock_and_fetches_keep_the_confirmation() {
        let fetching = run(loaded(), [Message::Refresh, Message::Act(Action::Merge)]).0;
        let (app, effect) = run(
            fetching,
            [
                Message::Tick,
                Message::Fetched(0, reports().remove(0)),
                Message::Confirm,
            ],
        );
        assert_eq!(effect, Effect::Act(Action::Merge, first_pull_request()));
        assert_eq!(first_switch(&app), Some(Checkbox::Moving));
    }

    #[test]
    fn a_successful_merge_turns_the_switch_on_until_a_fetch_drops_the_pull_request() {
        let app = merged();
        assert_eq!(first_switch(&app), Some(Checkbox::On));
        assert_eq!(app.rows()[0], loaded().rows()[0].clone().merged());
        assert_eq!(app.rows()[1], loaded().rows()[1], "the other rows stay");
        assert_eq!(app.selected(), Some(0));
        assert_eq!(app.status(), "Merged a/b#1");
        assert_eq!(
            run(app.clone(), [Message::Act(Action::Merge), Message::Confirm]).1,
            Effect::None,
            "already merged"
        );

        let without_it = report(
            "a/b",
            Ok(vec![pull_request(
                2,
                PrState::Open,
                "http://github.com/a/b/pull/2",
            )]),
        );
        let dropped = run(app, [Message::Refresh, Message::Fetched(0, without_it)]).0;
        assert_eq!(first_switch(&dropped), Some(Checkbox::Off));
        assert_eq!(dropped.rows()[0].kind, RowKind::OpenPullRequest);
    }

    #[test]
    fn the_end_of_a_fetch_keeps_what_an_action_said() {
        let ask = [
            Message::Refresh,
            Message::Act(Action::Merge),
            Message::Confirm,
        ];
        let acted = |result| Message::Acted(Action::Merge, first_pull_request(), result);
        [
            ("in progress", None, "Merging a/b#1…"),
            ("done", Some(acted(Ok(()))), "Merged a/b#1"),
            (
                "failed",
                Some(acted(Err(SourceError::NotMergeable))),
                "Cannot merge a/b#1: not mergeable",
            ),
        ]
        .into_iter()
        .for_each(|(case, result, status)| {
            let messages = ask.clone().into_iter().chain(result);
            let app = run(loaded(), messages.chain(fetch_of(reports()))).0;
            assert_eq!(app.status(), status, "{case}");
            assert_eq!(app.light(), Light::Failed, "{case}: the fetch ended");
        });
    }

    #[test]
    fn a_failed_merge_leaves_the_switch_off() {
        let app = run(
            loaded(),
            [
                Message::Act(Action::Merge),
                Message::Confirm,
                Message::Acted(
                    Action::Merge,
                    first_pull_request(),
                    Err(SourceError::NotMergeable),
                ),
            ],
        )
        .0;
        assert_eq!(first_switch(&app), Some(Checkbox::Off));
        assert_eq!(app.status(), "Cannot merge a/b#1: not mergeable");
    }

    #[test]
    fn an_action_without_an_answer_does_not_claim_that_it_failed() {
        [
            (Action::Merge, "Merging a/b#1"),
            (Action::Close, "Closing a/b#1"),
        ]
        .into_iter()
        .for_each(|(action, start)| {
            let result = Err(SourceError::Unconfirmed);
            let messages = [
                Message::Act(action),
                Message::Confirm,
                Message::Acted(action, first_pull_request(), result),
            ];
            assert_eq!(
                run(loaded(), messages).0.status(),
                format!("{start}: no answer, refresh to see whether it was done")
            );
        });
    }

    #[test]
    fn only_one_merge_runs_at_a_time() {
        let merging = run(loaded(), [Message::Act(Action::Merge), Message::Confirm]).0;
        let (app, effect) = run(
            merging,
            [
                Message::Move(Move::Down),
                Message::Act(Action::Merge),
                Message::Confirm,
            ],
        );
        assert_eq!(effect, Effect::None);
        assert_eq!(
            app.checkbox(&app.rows()[1], Action::Merge),
            Some(Checkbox::Off)
        );
    }

    #[test]
    fn other_rows_cannot_be_merged() {
        let (app, effect) = moves([Move::Last]).update(Message::Act(Action::Merge));
        assert_eq!(effect, Effect::None);
        assert_eq!(app.status(), NOT_A_PULL_REQUEST);
        assert_eq!(app.checkbox(&app.rows()[3], Action::Merge), None);
    }

    /// The checkboxes of the first row in the Merge and Close columns.
    fn first_checkboxes(app: &App) -> [Option<Checkbox>; 2] {
        [Action::Merge, Action::Close].map(|action| app.checkbox(&app.rows()[0], action))
    }

    #[test]
    fn closing_asks_for_confirmation_first() {
        let (app, effect) = loaded().update(Message::Act(Action::Close));
        assert_eq!(effect, Effect::None);
        assert_eq!(app.status(), format!("{CONFIRM_CLOSE} a/b#1"));
        assert_eq!(
            first_checkboxes(&app),
            [Some(Checkbox::Off), Some(Checkbox::Confirming)]
        );

        let (app, effect) = app.update(Message::Confirm);
        assert_eq!(effect, Effect::Act(Action::Close, first_pull_request()));
        assert_eq!(app.status(), "Closing a/b#1…");
        assert_eq!(
            first_checkboxes(&app),
            [Some(Checkbox::Off), Some(Checkbox::Moving)]
        );
    }

    /// Terminals send the repeats of a key held down as ordinary presses.
    #[test]
    fn holding_the_key_of_an_action_never_does_it() {
        [Action::Merge, Action::Close]
            .into_iter()
            .for_each(|action| {
                let app = (0..20).fold(loaded(), |app, _| {
                    let (app, effect) = app.update(Message::Act(action));
                    assert_eq!(effect, Effect::None, "{action:?}");
                    app
                });
                assert_eq!(app.status(), format!("{} a/b#1", action.confirmation()));
            });
    }

    #[test]
    fn confirming_without_a_question_does_nothing() {
        assert_eq!(loaded().update(Message::Confirm), (loaded(), Effect::None));
    }

    #[test]
    fn the_key_of_the_other_action_changes_the_question() {
        [
            (Action::Merge, Action::Close),
            (Action::Close, Action::Merge),
        ]
        .into_iter()
        .for_each(|(first, second)| {
            let (app, effect) = run(loaded(), [Message::Act(first), Message::Act(second)]);
            assert_eq!(effect, Effect::None, "{first:?} then {second:?}");
            assert_eq!(
                app.status(),
                format!("{} a/b#1", second.confirmation()),
                "{first:?} then {second:?} asks for {second:?}"
            );
            assert_eq!(
                app.update(Message::Confirm).1,
                Effect::Act(second, first_pull_request()),
                "{first:?} then {second:?} does {second:?}"
            );
        });
    }

    #[test]
    fn a_successful_close_shows_the_row_closed_until_a_fetch_drops_it() {
        let app = closed();
        assert_eq!(first_checkboxes(&app), [None, Some(Checkbox::On)]);
        assert_eq!(app.rows()[0], loaded().rows()[0].clone().closed());
        assert_eq!(app.status(), "Closed a/b#1");
        [Action::Merge, Action::Close]
            .into_iter()
            .for_each(|action| {
                assert_eq!(
                    run(app.clone(), [Message::Act(action), Message::Confirm]).1,
                    Effect::None,
                    "{action:?} after closing"
                );
            });
    }

    /// A fetch that was already running may have read the pull request before it was closed.
    #[test]
    fn a_fetch_in_progress_does_not_reopen_what_was_just_done() {
        [
            (Action::Merge, RowKind::MergedPullRequest),
            (Action::Close, RowKind::ClosedPullRequest),
        ]
        .into_iter()
        .for_each(|(action, kind)| {
            let messages = [
                Message::Refresh,
                Message::Act(action),
                Message::Confirm,
                Message::Acted(action, first_pull_request(), Ok(())),
            ];
            let app = run(loaded(), messages.into_iter().chain(fetch_of(reports()))).0;
            assert_eq!(app.rows()[0].kind, kind, "{action:?}");
        });
    }

    #[test]
    fn a_pull_request_reopened_later_can_be_closed_again() {
        let refreshing = run(closed(), [Message::Refresh]).0;
        assert_eq!(
            refreshing.rows()[0].kind,
            RowKind::ClosedPullRequest,
            "until its project arrives"
        );
        let failed = report("a/b", Err(SourceError::NotFound));
        let after_a_failure = run(closed(), refresh_of(vec![failed])).0;

        [
            ("refreshed", closed()),
            ("after a failure", after_a_failure),
        ]
        .into_iter()
        .for_each(|(case, app)| {
            let app = run(app, refresh_of(reports())).0;
            assert_eq!(app.rows()[0].kind, RowKind::OpenPullRequest, "{case}");
            assert_eq!(
                app.status(),
                "2 open pull requests in 3 projects, 1 failed",
                "{case}"
            );
            let again = [
                Message::Move(Move::First),
                Message::Act(Action::Close),
                Message::Confirm,
            ];
            assert_eq!(
                run(app, again).1,
                Effect::Act(Action::Close, first_pull_request()),
                "{case}"
            );
        });
    }

    #[test]
    fn a_merged_row_has_no_close_checkbox() {
        assert_eq!(first_checkboxes(&merged()), [Some(Checkbox::On), None]);
    }

    #[test]
    fn a_failed_close_leaves_the_checkbox_off() {
        let app = run(
            loaded(),
            [
                Message::Act(Action::Close),
                Message::Confirm,
                Message::Acted(
                    Action::Close,
                    first_pull_request(),
                    Err(SourceError::Unauthorized),
                ),
            ],
        )
        .0;
        assert_eq!(
            first_checkboxes(&app),
            [Some(Checkbox::Off), Some(Checkbox::Off)]
        );
        assert_eq!(app.status(), "Cannot close a/b#1: unauthorized");
    }

    #[test]
    fn a_close_waits_for_a_merge_in_progress() {
        let merging = run(loaded(), [Message::Act(Action::Merge), Message::Confirm]).0;
        let (app, effect) = run(
            merging,
            [
                Message::Move(Move::Down),
                Message::Act(Action::Close),
                Message::Confirm,
            ],
        );
        assert_eq!(effect, Effect::None);
        assert_eq!(
            app.checkbox(&app.rows()[1], Action::Close),
            Some(Checkbox::Off)
        );
    }

    #[test]
    fn workflow_runs_arrive_per_project_and_stay_until_replaced() {
        use crate::adapter::view::fixtures::{run as workflow, runs};
        use crate::domain::model::RunStatus;
        let busy = runs("e/f", Ok(vec![workflow("CI", RunStatus::InProgress)]));
        let app = loading();
        assert!(app.runs_pending());
        assert_eq!(app.runs().count(), 0);

        let app = run(app, [Message::RunsFetched(2, busy.clone())]).0;
        assert!(app.runs_pending(), "two projects still pending");
        assert_eq!(app.runs().collect::<Vec<_>>(), [&busy]);

        let all = run(
            app,
            [
                Message::RunsFetched(0, runs("a/b", Ok(vec![]))),
                Message::RunsFetched(1, runs("c/d", Ok(vec![]))),
            ],
        )
        .0;
        assert!(!all.runs_pending());
        let refreshing = run(all, [Message::Refresh]).0;
        assert_eq!(
            refreshing.runs().count(),
            3,
            "a refresh keeps the last runs"
        );
        let idle = runs("e/f", Ok(vec![]));
        let replaced = run(refreshing, [Message::RunsFetched(2, idle.clone())]).0;
        assert_eq!(replaced.runs().last(), Some(&idle));
    }

    #[test]
    fn replaces_only_the_item_at_the_index() {
        [(0, vec![9, 2, 3]), (2, vec![1, 2, 9]), (3, vec![1, 2, 3])]
            .into_iter()
            .for_each(|(index, expected)| {
                assert_eq!(
                    replace_at(vec![1, 2, 3], index, 9),
                    expected,
                    "index {index}"
                );
            });
    }
}
