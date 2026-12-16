//! Exercise the GitHub Tokio Adapters with a GitHub App on a private scratch repository.
//!
//! Run with `--app-id ID --private-key PATH --repo OWNER/scratchpad`. The command
//! creates temporary GitHub branches, pull requests, labels, and commit statuses.
//! See the README for the checks and cleanup behavior.

mod adapter;
mod checks;
mod fixture;
#[cfg(test)]
mod tests;

use std::{collections::BTreeSet, path::PathBuf, process::ExitCode, sync::Arc};

use clap::Parser;
use ganzir_config::Secret;
use ganzir_github::{Permissions, Repository};
use ganzir_github_app::{
    AppAuth, AppKey, CONNECT_TIMEOUT, GithubApp, READ_TIMEOUT, REQUEST_TIMEOUT,
    startup::{app_slug, repository_installation},
    system_clock,
};
use ganzir_http_client_tokio::Reqwest;

use adapter::Adapters;
use checks::{BASIC, WORKFLOW};
use fixture::Remote;

type Result<T> = std::result::Result<T, String>;

const API: &str = "https://api.github.com";

#[derive(Parser)]
#[command(
    about,
    disable_version_flag = true,
    after_help = "Run with --list by itself to show check names and permission sets."
)]
struct Args {
    /// Numeric ID of the GitHub App installed on the scratch repository.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
    app_id: u64,
    /// Path to the GitHub App's PEM file.
    #[arg(long)]
    private_key: PathBuf,
    /// Private scratch repository, as OWNER/scratchpad.
    #[arg(long, value_parser = scratch_repo)]
    repo: Repository,
    /// Run a named check and its prerequisites. May be repeated.
    #[arg(long)]
    only: Vec<String>,
}

fn scratch_repo(value: &str) -> Result<Repository> {
    let (owner, name) = value.split_once('/').ok_or("expected OWNER/scratchpad")?;
    if owner.is_empty()
        || !owner
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        || !name.eq_ignore_ascii_case("scratchpad")
    {
        return Err("expected OWNER/scratchpad".into());
    }
    Ok(Repository {
        owner: owner.into(),
        name: name.into(),
    })
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "could not start Tokio".into())
}

fn operation_runtime() -> Result<ganzir_tokio::MultiThread> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .ok()
        .and_then(|runtime| runtime.try_into().ok())
        .ok_or_else(|| "could not start Tokio".into())
}

enum Verdict {
    Pass(String),
    Fail(String),
    Skip(String),
}

#[derive(Default)]
struct Report {
    seen: BTreeSet<String>,
    counts: [usize; 3],
}

impl Report {
    fn line(&mut self, name: &str, verdict: Verdict) {
        let (status, index, detail) = match verdict {
            Verdict::Pass(detail) => ("PASS", 0, detail),
            Verdict::Fail(detail) => ("FAIL", 1, detail),
            Verdict::Skip(detail) => ("SKIP", 2, detail),
        };
        self.counts[index] += 1;
        self.seen.insert(name.into());
        let detail: String = detail
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        println!("{status} {name}: {detail}");
    }

    fn complete(&self) -> ExitCode {
        let [passed, failed, skipped] = self.counts;
        println!("Summary: {passed} passed, {failed} failed, {skipped} skipped");
        if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }
}

fn token_checks() -> Vec<(String, Permissions)> {
    let mut sets = vec![
        ("token-app-metadata".into(), Permissions::METADATA),
        ("token-fixture-contents-read".into(), fixture::CONTENTS_READ),
        ("token-fixture-issues-write".into(), fixture::ISSUES_WRITE),
    ];
    for (operation, permissions) in adapter::permission_sets() {
        for (index, set) in permissions.iter().enumerate() {
            let name = if permissions.len() == 1 {
                format!("token-{operation}")
            } else {
                format!(
                    "token-{operation}-{}",
                    if index == 0 {
                        "refuse-workflows"
                    } else {
                        "allow-workflows"
                    }
                )
            };
            sets.push((name, *set));
        }
    }
    sets
}

fn run(args: Args, report: &mut Report, api: &str) -> Result<()> {
    let tokens_to_check = token_checks();
    let names = || {
        BASIC
            .iter()
            .chain(WORKFLOW.iter())
            .copied()
            .chain(tokens_to_check.iter().map(|(name, _)| name.as_str()))
    };
    if args
        .only
        .iter()
        .any(|selected| !names().any(|name| name == selected))
    {
        return Err("unknown --only name. Use --list to show check names".into());
    }
    let selected = |name: &str| args.only.is_empty() || args.only.iter().any(|item| item == name);
    println!("Repository {} | GitHub App {}", args.repo, args.app_id);
    let rt = runtime()?;
    // Every operation runs on a runtime of its own. A pooled connection would
    // stay with the runtime that opened it, which nobody drives afterwards,
    // so the next call on it would hang. Keep no idle connections.
    let builder = || {
        reqwest::Client::builder()
            .user_agent("plugins-live-check")
            .pool_max_idle_per_host(0)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
    };
    let client =
        Arc::new(Reqwest::new(builder()).map_err(|_| "could not configure the HTTP Adapter")?);
    let rest = builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "could not configure fixture HTTP")?;
    let pem =
        std::fs::read_to_string(args.private_key).map_err(|_| "could not read the App PEM file")?;
    let key = AppKey::from_pem(Secret::new(pem)).map_err(|_| "could not parse the App PEM file")?;
    let auth = AppAuth::new(key, args.app_id, Arc::clone(&client), api, system_clock());
    let installation = repository_installation(
        &args.repo,
        |path| rt.block_on(auth.get(path)),
        |text| auth.hide(text),
    )
    .map_err(|error| error.to_string())?;
    let needs_bot = [
        "comment",
        "review-comment",
        "approve",
        "request-changes",
        "list-comments",
        "list-reviews",
        "list-review-comments",
    ]
    .into_iter()
    .any(selected);
    let slug = if needs_bot {
        Some(
            app_slug(|path| rt.block_on(auth.get(path)), |text| auth.hide(text))
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    let owner = installation.account.clone();
    let tokens = Arc::new(GithubApp::new(auth, installation));
    let remote = Remote {
        repo: args.repo,
        api: api.into(),
        rt,
        rest,
        tokens: tokens.clone(),
        status_token: std::env::var(fixture::STATUS_TOKEN_VAR)
            .ok()
            .filter(|token| !token.is_empty()),
    };
    let metadata = remote.metadata()?;
    let adapters = Adapters {
        tokens,
        client,
        api: api.into(),
    };
    for (name, permissions) in &tokens_to_check {
        if selected(name) {
            let result = remote.rt.block_on(
                remote
                    .tokens
                    .mint_fresh(std::slice::from_ref(&remote.repo), *permissions),
            );
            let verdict = match result {
                Ok(_) => Verdict::Pass(format!("exact grant for {} ({permissions})", remote.repo)),
                Err(error) => Verdict::Fail(format!("grant for ({permissions}) rejected: {error}")),
            };
            report.line(name, verdict);
        }
    }

    for (names, scenario) in [
        (BASIC, checks::basic as checks::Scenario),
        (WORKFLOW, checks::workflow),
    ] {
        if !names.iter().copied().any(selected) {
            continue;
        }
        let result =
            fixture::Fixture::new(&remote, &adapters, &metadata, report).and_then(|mut fixture| {
                let result = scenario(&mut fixture, &selected, &owner, slug.as_deref());
                fixture.cleanup();
                result
            });
        for name in names.iter().copied().filter(|name| selected(name)) {
            if !report.seen.contains(name) {
                let detail = result
                    .as_ref()
                    .err()
                    .map_or("prerequisite failed", String::as_str);
                report.line(name, Verdict::Fail(format!("prerequisite: {detail}")));
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    if std::env::args_os().len() == 2
        && std::env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "--list")
    {
        for name in BASIC.iter().chain(WORKFLOW.iter()) {
            println!("{name}");
        }
        for (name, permissions) in token_checks() {
            println!("{name}: {permissions}");
        }
        return ExitCode::SUCCESS;
    }
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(error) if error.kind() == clap::error::ErrorKind::DisplayHelp => {
            print!("{error}");
            return ExitCode::SUCCESS;
        }
        Err(_) => {
            eprintln!("Invalid arguments. Use --help for usage or --list for check names.");
            return ExitCode::from(2);
        }
    };
    let mut report = Report::default();
    if let Err(error) = run(args, &mut report, API) {
        report.line("setup", Verdict::Fail(error));
    }
    report.complete()
}
