//! Builders shared by the integration tests. Each test file is its own crate, so it includes this
//! module with `mod common;`.

use pr_checker::domain::model::{
    CommitSha, Mergeable, PrNumber, PrState, PrTitle, PrUrl, Project, PullRequest, RunStatus,
    WorkflowRun,
};

/// The commit at the head of the sample pull requests.
pub const HEAD: &str = "6dcb09b5b57875f334f61aebed695e2e4193db5e";

/// Parses an `owner/repo` project.
pub fn project(name: &str) -> Project {
    name.parse().unwrap()
}

/// The pull request #`number`, titled `title {number}`, at `https://github.com/o/r/pull/{number}`.
pub fn pull_request(number: u64, state: PrState, mergeable: Mergeable) -> PullRequest {
    PullRequest {
        number: PrNumber::from(number),
        title: PrTitle::from(format!("title {number}")),
        state,
        mergeable,
        url: PrUrl::from(format!("https://github.com/o/r/pull/{number}")),
        head: CommitSha::from(HEAD.to_owned()),
    }
}

/// The workflow run `name` on `main`, triggered by a push.
pub fn workflow_run(name: &str, status: RunStatus) -> WorkflowRun {
    WorkflowRun {
        name: name.to_owned(),
        branch: "main".to_owned(),
        event: "push".to_owned(),
        status,
    }
}
