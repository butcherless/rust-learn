//! Composition root.

use std::env;
use std::io;
use std::process::ExitCode;

use anyhow::{Context, bail};
use clap::Parser;
use pr_checker::adapter::cli::args::Args;
use pr_checker::adapter::cli::render::print;
use pr_checker::adapter::config::load_projects;
use pr_checker::adapter::github::{DEFAULT_BASE_URL, GithubClient, GithubToken};
use pr_checker::adapter::tui;
use pr_checker::domain::model::Project;
use pr_checker::service::{MAX_CONCURRENCY, ProjectReport, has_failures, list_open_prs};

const EXIT_FAILURES: u8 = 1;
const EXIT_STARTUP: u8 = 2;
const TOKEN_VARIABLE: &str = "GITHUB_TOKEN";

#[tokio::main]
async fn main() -> ExitCode {
    match run(&Args::parse()).await {
        Ok(reports) => ExitCode::from(exit_status(&reports)),
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(EXIT_STARTUP)
        }
    }
}

/// Wires the adapters and shows the reports in the requested mode.
async fn run(args: &Args) -> anyhow::Result<Vec<ProjectReport>> {
    let (client, projects) = startup(args)?;
    if args.tui {
        tui::run(&client, projects)
            .await
            .context("cannot run the terminal UI")
    } else {
        let reports = list_open_prs(&client, projects, MAX_CONCURRENCY).await;
        print(&mut io::stdout().lock(), &reports).context("cannot write the table")?;
        Ok(reports)
    }
}

/// The exit status of a run that showed `reports`. A number, because `ExitCode` can't be compared.
fn exit_status(reports: &[ProjectReport]) -> u8 {
    if has_failures(reports) {
        EXIT_FAILURES
    } else {
        0
    }
}

fn startup(args: &Args) -> anyhow::Result<(GithubClient, Vec<Project>)> {
    let projects = load_projects(&args.config).context("cannot load the project list")?;
    let client = GithubClient::new(DEFAULT_BASE_URL, read_token()?)?;
    Ok((client, projects))
}

fn read_token() -> anyhow::Result<GithubToken> {
    match env::var(TOKEN_VARIABLE) {
        Ok(value) if !value.is_empty() => Ok(GithubToken::new(value)),
        Ok(_) | Err(env::VarError::NotPresent) => {
            bail!("the {TOKEN_VARIABLE} environment variable is missing or empty")
        }
        Err(env::VarError::NotUnicode(_)) => {
            bail!("the {TOKEN_VARIABLE} environment variable is not valid UTF-8")
        }
    }
}

#[cfg(test)]
mod tests {
    use pr_checker::domain::error::SourceError;

    use super::*;

    #[test]
    fn exits_with_1_when_any_project_failed() {
        let report = |outcome| ProjectReport {
            project: "a/b".parse().unwrap(),
            outcome,
        };
        let ok = || report(Ok(vec![]));
        let failed = || report(Err(SourceError::InvalidResponse("bad".to_owned())));
        [
            ("no projects", vec![], 0),
            ("all listed", vec![ok(), ok()], 0),
            ("one of them failed", vec![ok(), failed()], 1),
            ("all failed", vec![failed()], 1),
        ]
        .into_iter()
        .for_each(|(case, reports, expected)| {
            assert_eq!(exit_status(&reports), expected, "{case}");
        });
    }
}
