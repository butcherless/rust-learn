//! `GithubClient` against a local mock server. No real network is used.
//!
//! The full status-to-error table is unit tested next to `map_status`; these tests check the
//! wiring: the request sent, the body decoded, and the status and headers reaching the mapping.

mod common;

use std::net::TcpListener;
use std::time::{Duration, Instant};

use common::{HEAD, project, pull_request, workflow_run};
use futures::future::join_all;
use pr_checker::adapter::github::{GithubClient, GithubToken, MAX_IN_FLIGHT};
use pr_checker::domain::error::SourceError;
use pr_checker::domain::model::{CommitSha, Mergeable, PrNumber, PrState, PullRequest, RunStatus};
use pr_checker::domain::port::{
    PullRequestCloser, PullRequestMerger, PullRequestSource, WorkflowRunSource,
};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, header_exists, method, path, query_param};
use wiremock::{Mock, MockBuilder, MockServer, ResponseTemplate};

/// The project the tests ask about.
const PROJECT: &str = "acme/widgets";
/// The name of the workflow run the tests list.
const WORKFLOW: &str = "Deploy";

const PULLS_PATH: &str = "/repos/acme/widgets/pulls";
const TOKEN: &str = "test-token";

/// A mock of the pulls endpoint, to refine with more matchers.
fn pulls() -> MockBuilder {
    Mock::given(method("GET")).and(path(PULLS_PATH))
}

/// A mock of the endpoint of pull request #`number`.
fn pull(number: u64) -> MockBuilder {
    Mock::given(method("GET")).and(path(format!("{PULLS_PATH}/{number}")))
}

/// Fetches the project from the API at `base_url`.
async fn fetch_at(base_url: &str) -> Result<Vec<PullRequest>, SourceError> {
    GithubClient::new(base_url, GithubToken::new(TOKEN))
        .unwrap()
        .open_pull_requests(&project(PROJECT))
        .await
}

/// Fetches the project from a server that only knows `mocks`. Expectations set on them are
/// verified when the server is dropped at the end.
async fn fetch_from(
    mocks: impl IntoIterator<Item = Mock>,
) -> Result<Vec<PullRequest>, SourceError> {
    let server = MockServer::start().await;
    join_all(mocks.into_iter().map(|mock| mock.mount(&server))).await;
    fetch_at(&server.uri()).await
}

/// Fetches the project from a server whose list endpoint always answers with `response`.
async fn fetch(response: ResponseTemplate) -> Result<Vec<PullRequest>, SourceError> {
    fetch_from([pulls().respond_with(response)]).await
}

/// The API's JSON for `pull_request(number, …)`, as the list endpoint returns it.
fn pull_request_json(number: u64, draft: bool) -> Value {
    json!({
        "number": number,
        "title": format!("title {number}"),
        "state": "open",
        "html_url": format!("https://github.com/o/r/pull/{number}"),
        "draft": draft,
        "head": {"sha": HEAD},
    })
}

/// A response with the list of pull requests `numbers`, none of them a draft.
fn listing(numbers: &[u64]) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(
        numbers
            .iter()
            .map(|&number| pull_request_json(number, false))
            .collect::<Value>(),
    )
}

/// A response with pull request #`number`, as the single pull request endpoint returns it.
fn detail(number: u64, draft: bool, mergeable: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(with_field(
        pull_request_json(number, draft),
        "mergeable",
        mergeable,
    ))
}

/// `object` with one more field, such as one the client does not know.
fn with_field(mut object: Value, key: &str, value: Value) -> Value {
    object[key] = value;
    object
}

#[tokio::test]
async fn maps_pull_requests_with_their_mergeability() {
    let body = json!([
        with_field(pull_request_json(1, false), "ignored", json!("unknown")),
        pull_request_json(2, true),
        pull_request_json(3, false),
    ]);
    let mocks = [
        pulls().respond_with(ResponseTemplate::new(200).set_body_json(body)),
        pull(1).respond_with(detail(1, false, json!(true))),
        pull(2).respond_with(detail(2, true, json!(false))),
        pull(3).respond_with(detail(3, false, Value::Null)),
    ];

    assert_eq!(
        fetch_from(mocks).await,
        Ok(vec![
            pull_request(1, PrState::Open, Mergeable::Yes),
            pull_request(2, PrState::Draft, Mergeable::No),
            pull_request(3, PrState::Open, Mergeable::Unknown),
        ])
    );
}

#[tokio::test]
async fn empty_array_gives_empty_vec() {
    let result = fetch(ResponseTemplate::new(200).set_body_json(json!([]))).await;
    assert_eq!(result, Ok(vec![]));
}

/// `mock` refined with the headers that every request carries.
fn with_api_headers(mock: MockBuilder) -> MockBuilder {
    mock.and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .and(header("accept", "application/vnd.github+json"))
        .and(header("x-github-api-version", "2022-11-28"))
        .and(header_exists("user-agent"))
}

#[tokio::test]
async fn sends_expected_requests() {
    let mocks = [
        with_api_headers(pulls())
            .and(query_param("state", "open"))
            .and(query_param("per_page", "100"))
            .respond_with(listing(&[1]))
            .expect(1),
        with_api_headers(pull(1))
            .respond_with(detail(1, false, json!(true)))
            .expect(1),
    ];

    assert_eq!(
        fetch_from(mocks).await,
        Ok(vec![pull_request(1, PrState::Open, Mergeable::Yes)])
    );
}

#[tokio::test]
async fn a_pull_request_closed_after_the_list_was_made_is_left_out() {
    let closed = with_field(pull_request_json(1, false), "state", json!("closed"));
    let mocks = [
        pulls().respond_with(listing(&[1, 2])),
        pull(1).respond_with(ResponseTemplate::new(200).set_body_json(closed)),
        pull(2).respond_with(detail(2, false, json!(true))),
    ];

    assert_eq!(
        fetch_from(mocks).await,
        Ok(vec![pull_request(2, PrState::Open, Mergeable::Yes)])
    );
}

#[tokio::test]
async fn a_failing_pull_request_fails_the_project() {
    let mocks = [
        pulls().respond_with(listing(&[1, 2])),
        pull(1).respond_with(detail(1, false, json!(true))),
        pull(2).respond_with(ResponseTemplate::new(404)),
    ];

    assert_eq!(fetch_from(mocks).await, Err(SourceError::NotFound));
}

#[tokio::test]
async fn maps_error_statuses() {
    let cases = [
        (ResponseTemplate::new(404), SourceError::NotFound),
        (
            ResponseTemplate::new(403).insert_header("x-ratelimit-remaining", "0"),
            SourceError::RateLimited(None),
        ),
        (
            ResponseTemplate::new(403).insert_header("retry-after", "30"),
            SourceError::RateLimited(Some(30)),
        ),
    ];

    let results = join_all(
        cases.map(|(response, expected)| async move { (fetch(response).await, expected) }),
    )
    .await;

    results
        .into_iter()
        .for_each(|(result, expected)| assert_eq!(result, Err(expected)));
}

#[tokio::test]
async fn malformed_json_is_invalid_response() {
    let result = fetch(ResponseTemplate::new(200).set_body_string("not json")).await;
    assert!(
        matches!(result, Err(SourceError::InvalidResponse(_))),
        "result: {result:?}"
    );
}

#[tokio::test]
async fn unreachable_server_is_unavailable_without_leaking_the_url() {
    // Bind a free port, then close it, so connecting is refused.
    let address = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .unwrap();
    let base_url = format!("http://{address}");

    let result = fetch_at(&base_url).await;

    match result {
        Err(SourceError::Unavailable(message)) => assert!(
            !message.contains(&address.to_string()),
            "the message must not include the URL: {message}"
        ),
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

/// A mock of the merge endpoint of pull request #`number`.
fn merge(number: u64) -> MockBuilder {
    Mock::given(method("PUT")).and(path(format!("{PULLS_PATH}/{number}/merge")))
}

/// Merges pull request #7 on a server that only knows `mock`.
async fn merge_on(mock: Mock) -> Result<(), SourceError> {
    let server = MockServer::start().await;
    mock.mount(&server).await;
    GithubClient::new(&server.uri(), GithubToken::new(TOKEN))
        .unwrap()
        .merge(
            &project(PROJECT),
            PrNumber::from(7),
            &CommitSha::from(HEAD.to_owned()),
        )
        .await
}

#[tokio::test]
async fn merges_the_fetched_head_with_a_merge_commit() {
    let mock = with_api_headers(merge(7))
        .and(body_json(json!({"merge_method": "merge", "sha": HEAD})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": "e5bd3914e2e596debea16f433f57875b5b90bcd6",
            "merged": true,
            "message": "Pull Request successfully merged",
        })))
        .expect(1);

    assert_eq!(merge_on(mock).await, Ok(()));
}

#[tokio::test]
async fn a_merge_github_refuses_says_why() {
    let cases = [
        (405, SourceError::NotMergeable),
        (409, SourceError::HeadChanged),
    ];
    for (status, expected) in cases {
        let mock = merge(7).respond_with(ResponseTemplate::new(status));
        assert_eq!(merge_on(mock).await, Err(expected), "HTTP {status}");
    }
}

/// Closes pull request #7 on a server that only knows `mock`.
async fn close_on(mock: Mock) -> Result<(), SourceError> {
    let server = MockServer::start().await;
    mock.mount(&server).await;
    GithubClient::new(&server.uri(), GithubToken::new(TOKEN))
        .unwrap()
        .close(&project(PROJECT), PrNumber::from(7))
        .await
}

#[tokio::test]
async fn closes_by_updating_the_state() {
    let mock = with_api_headers(Mock::given(method("PATCH")).and(path(format!("{PULLS_PATH}/7"))))
        .and(body_json(json!({"state": "closed"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request_json(7, false)))
        .expect(1);

    assert_eq!(close_on(mock).await, Ok(()));
}

#[tokio::test]
async fn a_close_without_permission_is_unauthorized() {
    let mock = Mock::given(method("PATCH"))
        .and(path(format!("{PULLS_PATH}/7")))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({"message": "Forbidden"})));

    assert_eq!(close_on(mock).await, Err(SourceError::Unauthorized));
}

/// How long the client of the tests below waits for an answer.
const TIMEOUT: Duration = Duration::from_millis(500);

/// Merges and closes pull request #7 on a server that answers both with `write`, and then the
/// pull request with `read`.
async fn write_and_read(
    write: ResponseTemplate,
    read: ResponseTemplate,
) -> [Result<(), SourceError>; 2] {
    let server = MockServer::start().await;
    let mocks = [
        merge(7).respond_with(write.clone()),
        Mock::given(method("PATCH")).respond_with(write),
        pull(7).respond_with(read),
    ];
    join_all(mocks.into_iter().map(|mock| mock.mount(&server))).await;
    let client =
        GithubClient::with_timeout(&server.uri(), GithubToken::new(TOKEN), TIMEOUT).unwrap();
    let (widgets, number) = (project(PROJECT), PrNumber::from(7));
    let head = CommitSha::from(HEAD.to_owned());
    [
        client.merge(&widgets, number, &head).await,
        client.close(&widgets, number).await,
    ]
}

/// GitHub may do the change and still not say so in time, so the pull request tells.
#[tokio::test]
async fn a_change_without_an_answer_is_checked_on_the_pull_request() {
    let state = |state: &str, merged: bool| {
        let body = with_field(pull_request_json(7, false), "state", json!(state));
        ResponseTemplate::new(200).set_body_json(with_field(body, "merged", json!(merged)))
    };
    let late = || ResponseTemplate::new(200).set_delay(4 * TIMEOUT);
    let unknown = || Err(SourceError::Unconfirmed);
    let cases = [
        (
            "late, merged",
            late(),
            state("closed", true),
            [Ok(()), unknown()],
        ),
        (
            "late, closed",
            late(),
            state("closed", false),
            [unknown(), Ok(())],
        ),
        (
            "late, open",
            late(),
            state("open", false),
            [unknown(), unknown()],
        ),
        (
            "late, unreadable",
            late(),
            ResponseTemplate::new(500),
            [unknown(), unknown()],
        ),
        (
            "server error, merged",
            ResponseTemplate::new(502),
            state("closed", true),
            [Ok(()), unknown()],
        ),
    ];

    let results = join_all(cases.map(|(case, write, read, expected)| async move {
        (case, write_and_read(write, read).await, expected)
    }))
    .await;

    results
        .into_iter()
        .for_each(|(case, result, expected)| assert_eq!(result, expected, "{case}"));
}

#[tokio::test]
async fn a_change_that_never_reached_github_is_unavailable() {
    // Bind a free port, then close it, so connecting is refused.
    let address = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .unwrap();
    let client = GithubClient::new(&format!("http://{address}"), GithubToken::new(TOKEN)).unwrap();

    let result = client.close(&project(PROJECT), PrNumber::from(7)).await;

    assert!(
        matches!(result, Err(SourceError::Unavailable(_))),
        "result: {result:?}"
    );
}

/// A workflow run as the API returns it, with only the fields that are read.
fn run_json(name: &str, status: &str) -> Value {
    json!({"name": name, "head_branch": "main", "event": "push", "status": status})
}

#[tokio::test]
async fn lists_the_unfinished_workflow_runs_of_the_newest_page() {
    let server = MockServer::start().await;
    with_api_headers(Mock::given(method("GET")).and(path("/repos/acme/widgets/actions/runs")))
        .and(query_param("per_page", "30"))
        .and(query_param("exclude_pull_requests", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total_count": 3,
            "workflow_runs": [
                run_json("CI", "in_progress"),
                run_json(WORKFLOW, "queued"),
                run_json("Old", "completed"),
            ],
        })))
        .expect(1)
        .mount(&server)
        .await;

    let runs = GithubClient::new(&server.uri(), GithubToken::new(TOKEN))
        .unwrap()
        .running_workflows(&project(PROJECT))
        .await;

    assert_eq!(
        runs,
        Ok(vec![
            workflow_run("CI", RunStatus::InProgress),
            workflow_run(WORKFLOW, RunStatus::Queued),
        ])
    );
}

#[tokio::test]
async fn workflow_runs_map_error_statuses() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/widgets/actions/runs"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let runs = GithubClient::new(&server.uri(), GithubToken::new(TOKEN))
        .unwrap()
        .running_workflows(&project(PROJECT))
        .await;

    assert_eq!(runs, Err(SourceError::NotFound));
}

/// GitHub advises against concurrent requests, so a client never has more than
/// [`MAX_IN_FLIGHT`] at a time: three times as many slow requests take three rounds.
#[tokio::test]
async fn requests_wait_in_a_queue_beyond_the_in_flight_limit() {
    const DELAY: Duration = Duration::from_millis(150);
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/widgets/actions/runs"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"total_count": 0, "workflow_runs": []}))
                .set_delay(DELAY),
        )
        .mount(&server)
        .await;
    let client = GithubClient::new(&server.uri(), GithubToken::new(TOKEN)).unwrap();
    let widgets = project(PROJECT);

    let started = Instant::now();
    let results =
        join_all((0..3 * MAX_IN_FLIGHT).map(|_| client.running_workflows(&widgets))).await;

    assert!(results.iter().all(Result::is_ok), "{results:?}");
    assert!(
        started.elapsed() >= 3 * DELAY,
        "took {:?}, less than three rounds",
        started.elapsed()
    );
}
