//! Inbound and presentation adapter: an interactive terminal UI.
//!
//! [`app`] holds the pure model; this module is the event loop that performs its effects. It
//! waits for keys, the blink clock, the reports of a fetch and the result of a merge or close at
//! the same time, so the screen keeps responding meanwhile.

pub mod app;
pub mod view;

use std::io;
use std::time::Duration;

use crossterm::event::EventStream;
use futures::{Stream, StreamExt, stream};
use ratatui::DefaultTerminal;
use tokio::time::{Interval, MissedTickBehavior};

use crate::adapter::tui::app::{Action, App, Effect, Message, message};
use crate::adapter::view::PrRef;
use crate::domain::model::{PrUrl, Project};
use crate::domain::port::{
    PullRequestCloser, PullRequestMerger, PullRequestSource, WorkflowRunSource,
};
use crate::service::{MAX_CONCURRENCY, ProjectReport, stream_open_prs, stream_running_workflows};

/// Half of the light's blink: lit, then dark (FR13).
const BLINK: Duration = Duration::from_millis(500);

/// Runs the UI until the user quits, and returns the last reports shown.
///
/// The terminal is restored before returning, also when the loop fails.
pub async fn run<S>(source: &S, projects: Vec<Project>) -> io::Result<Vec<ProjectReport>>
where
    S: PullRequestSource + PullRequestMerger + PullRequestCloser + WorkflowRunSource,
{
    let mut terminal = ratatui::try_init()?;
    let result = event_loop(&mut terminal, source, projects).await;
    let restored = ratatui::try_restore();
    result.and_then(|reports| restored.map(|()| reports))
}

async fn event_loop<S>(
    terminal: &mut DefaultTerminal,
    source: &S,
    projects: Vec<Project>,
) -> io::Result<Vec<ProjectReport>>
where
    S: PullRequestSource + PullRequestMerger + PullRequestCloser + WorkflowRunSource,
{
    let mut events = EventStream::new();
    let mut blink = tokio::time::interval(BLINK);
    blink.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut fetch = None;
    let mut acting = None;
    let (mut app, mut effect) = App::new(projects.clone());
    loop {
        let next = match effect {
            Effect::Quit => return Ok(app.into_reports()),
            Effect::Open(url) => Some(open_in_browser(url)),
            Effect::Fetch => {
                // Pull requests and workflow runs, each project's as soon as they arrive.
                let pull_requests = stream_open_prs(source, projects.clone(), MAX_CONCURRENCY)
                    .map(|(index, report)| Message::Fetched(index, report));
                let runs = stream_running_workflows(source, projects.clone(), MAX_CONCURRENCY)
                    .map(|(index, report)| Message::RunsFetched(index, report));
                fetch = Some(Box::pin(stream::select(pull_requests, runs)));
                blink.reset();
                next_message(
                    terminal,
                    &app,
                    &mut events,
                    &mut blink,
                    &mut fetch,
                    &mut acting,
                )
                .await?
            }
            Effect::Act(action, pull_request) => {
                acting = Some(Box::pin(act_on(source, action, pull_request)));
                next_message(
                    terminal,
                    &app,
                    &mut events,
                    &mut blink,
                    &mut fetch,
                    &mut acting,
                )
                .await?
            }
            Effect::None => {
                next_message(
                    terminal,
                    &app,
                    &mut events,
                    &mut blink,
                    &mut fetch,
                    &mut acting,
                )
                .await?
            }
        };
        (app, effect) = match next {
            Some(message) => app.update(message),
            None => (app, Effect::None),
        };
    }
}

fn open_in_browser(url: PrUrl) -> Message {
    let result = open::that_detached(url.as_str()).map_err(|error| error.to_string());
    Message::Opened(url, result)
}

async fn act_on<S: PullRequestMerger + PullRequestCloser>(
    source: &S,
    action: Action,
    pull_request: PrRef,
) -> Message {
    let (project, number) = (&pull_request.project, pull_request.number);
    // Only the merge depends on the commits: closing drops none.
    let result = match action {
        Action::Merge => source.merge(project, number, &pull_request.head).await,
        Action::Close => source.close(project, number).await,
    };
    Message::Acted(action, pull_request, result)
}

/// Draws `app` and waits for whichever comes first: a key, the blink clock or the next report,
/// these two only while fetching, or the end of the merge or close in progress. Events without a
/// message, such as a resize or an unbound key, give `None` so the screen is redrawn. A closed
/// event stream means quit.
async fn next_message<F, M>(
    terminal: &mut DefaultTerminal,
    app: &App,
    events: &mut EventStream,
    blink: &mut Interval,
    fetch: &mut Option<F>,
    acting: &mut Option<M>,
) -> io::Result<Option<Message>>
where
    F: Stream<Item = Message> + Unpin,
    M: Future<Output = Message> + Unpin,
{
    terminal.draw(|frame| view::draw(app, frame))?;
    let fetching = fetch.is_some();
    let busy = acting.is_some();
    tokio::select! {
        event = events.next() => Ok(match event.transpose()? {
            Some(event) => event.as_key_press_event().and_then(message),
            None => Some(Message::Quit),
        }),
        _ = blink.tick(), if fetching => Ok(Some(Message::Tick)),
        report = next_report(fetch), if fetching => Ok(Some(report)),
        done = action_result(acting), if busy => Ok(Some(done)),
    }
}

/// The result of the merge or close in progress, which also ends it.
async fn action_result<M: Future<Output = Message> + Unpin>(acting: &mut Option<M>) -> Message {
    match acting.as_mut() {
        Some(pending) => {
            let done = pending.await;
            *acting = None;
            done
        }
        None => futures::future::pending().await,
    }
}

/// The next report of the fetch, or [`Message::Finished`] when there are no more, which also
/// ends the fetch.
async fn next_report<F: Stream<Item = Message> + Unpin>(fetch: &mut Option<F>) -> Message {
    match fetch.as_mut() {
        Some(reports) => match reports.next().await {
            Some(report) => report,
            None => {
                *fetch = None;
                Message::Finished
            }
        },
        None => futures::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use std::future::{pending, ready};
    use std::sync::Mutex;

    use futures::FutureExt;

    use super::*;
    use crate::adapter::view::fixtures::head;
    use crate::domain::error::SourceError;
    use crate::domain::model::{CommitSha, PrNumber};

    const FAILURE: &str = "no way";

    /// Records the merges and closes asked of it; all of them fail if `fails`.
    #[derive(Default)]
    struct FakeWriter {
        calls: Mutex<Vec<(&'static str, String, PrNumber)>>,
        fails: bool,
    }

    impl FakeWriter {
        fn record(
            &self,
            operation: &'static str,
            project: &Project,
            number: PrNumber,
        ) -> Result<(), SourceError> {
            self.calls
                .lock()
                .unwrap()
                .push((operation, project.to_string(), number));
            if self.fails {
                Err(SourceError::InvalidResponse(FAILURE.to_owned()))
            } else {
                Ok(())
            }
        }
    }

    impl PullRequestMerger for FakeWriter {
        async fn merge(
            &self,
            project: &Project,
            number: PrNumber,
            merged: &CommitSha,
        ) -> Result<(), SourceError> {
            assert_eq!(merged, &head(), "merges the head that was fetched");
            self.record("merge", project, number)
        }
    }

    impl PullRequestCloser for FakeWriter {
        async fn close(&self, project: &Project, number: PrNumber) -> Result<(), SourceError> {
            self.record("close", project, number)
        }
    }

    fn pull_request() -> PrRef {
        PrRef {
            project: "a/b".parse().unwrap(),
            number: PrNumber::from(7),
            url: PrUrl::from("https://github.com/a/b/pull/7".to_owned()),
            head: head(),
        }
    }

    /// Merging and closing can't be undone from here: each action must ask for its own, once.
    #[tokio::test]
    async fn each_action_asks_only_for_its_own_operation_and_reports_the_result() {
        let failure = || Err(SourceError::InvalidResponse(FAILURE.to_owned()));
        let cases = [
            (Action::Merge, false, "merge", Ok(())),
            (Action::Close, false, "close", Ok(())),
            (Action::Merge, true, "merge", failure()),
            (Action::Close, true, "close", failure()),
        ];
        for (action, fails, operation, result) in cases {
            let writer = FakeWriter {
                fails,
                ..FakeWriter::default()
            };
            let message = act_on(&writer, action, pull_request()).await;
            let case = format!("{action:?}, fails: {fails}");
            assert_eq!(
                *writer.calls.lock().unwrap(),
                [(operation, "a/b".to_owned(), PrNumber::from(7))],
                "{case}"
            );
            assert_eq!(
                message,
                Message::Acted(action, pull_request(), result),
                "{case}"
            );
        }
    }

    #[tokio::test]
    async fn the_fetch_ends_after_its_last_report() {
        let mut fetch = Some(stream::iter([Message::Tick, Message::Refresh]));
        assert_eq!(next_report(&mut fetch).await, Message::Tick);
        assert_eq!(next_report(&mut fetch).await, Message::Refresh);
        assert!(fetch.is_some());
        assert_eq!(next_report(&mut fetch).await, Message::Finished);
        assert!(fetch.is_none());
        // Without a fetch there is nothing to wait for.
        assert_eq!(next_report(&mut fetch).now_or_never(), None);
    }

    #[tokio::test]
    async fn the_action_ends_with_its_result() {
        let mut acting = Some(ready(Message::Finished));
        assert_eq!(action_result(&mut acting).await, Message::Finished);
        assert!(acting.is_none());
        // Without one in progress it never answers, and one in progress is kept meanwhile.
        assert_eq!(action_result(&mut acting).now_or_never(), None);
        let mut unfinished = Some(pending::<Message>());
        assert_eq!(action_result(&mut unfinished).now_or_never(), None);
        assert!(unfinished.is_some());
    }
}
