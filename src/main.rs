#![forbid(unsafe_code)]

mod cache;
mod catalog;
mod chart;
mod check;
mod citations;
mod cli;
mod config;
mod distribution;
mod draft;
mod error;
mod expand;
mod google;
mod id;
mod index;
mod intake;
mod kipris;
mod kr;
mod lanes;
mod output;
mod prior_art;
mod xml;

use chrono::Utc;
use clap::{error::ErrorKind, Parser};
use cli::{Cli, Command};
use error::{Error, Result};
use id::PatentId;
use kipris::Client;
use serde_json::{json, Value};
use std::{
    io::{self, IsTerminal},
    process::ExitCode,
};

fn run(cli: Cli) -> Result<Value> {
    let fresh = cli.fresh || cli.refresh;
    let google_refresh = cli.refresh;
    let answer = match cli.command {
        Command::Search {
            query,
            paging,
            source,
        } => {
            if source.as_deref() == Some("google") {
                google::Client::new(google_refresh)
                    .and_then(|mut c| c.search(&query, paging))
                    .map_err(|e| e.provider("google"))?
            } else {
                Client::new(fresh)?.search(&query, paging, false)?
            }
        }
        Command::Applicant { name, paging } => Client::new(fresh)?.search(&name, paging, true)?,
        Command::Show { ref id } | Command::Claims { ref id } => {
            let parsed = PatentId::parse(id)?;
            let claims = matches!(cli.command, Command::Claims { .. });
            if parsed.country == "KR" {
                let id = PatentId::kr_application(id)?;
                Client::new(fresh)?.show(&id, claims)?
            } else {
                let command = if claims { "claims" } else { "show" };
                let indexed = if parsed.country == "US" && !google_refresh {
                    index::document(&parsed, command)?
                } else {
                    None
                };
                match indexed {
                    Some(answer) => answer,
                    None => google::Client::new(google_refresh)
                        .and_then(|mut c| c.document(&parsed, command))
                        .map_err(|e| e.provider("google"))?,
                }
            }
        }
        Command::Status { id } => {
            let parsed = PatentId::parse(&id)?;
            if parsed.country != "KR" {
                return Err(Error::new(
                    "unsupported_provider",
                    "International status requires OPS in phase 2b.",
                ));
            }
            let id = PatentId::kr_application(&id)?;
            Client::new(fresh)?.status(&id)?
        }
        Command::Family { id } => {
            PatentId::parse(&id)?;
            return Err(Error::new(
                "unsupported_provider",
                "Patent family data requires OPS in phase 2b.",
            ));
        }
        Command::Citations { id } => {
            let id = PatentId::parse(&id)?;
            google::Client::new(google_refresh)
                .and_then(|mut c| c.document(&id, "citations"))
                .map_err(|e| e.provider("google"))?
        }
        Command::Call {
            product,
            operation,
            params,
        } => {
            let op = catalog::resolve(&product, &operation)?;
            let mut args = op.raw_params(&params)?;
            if let Some(value) = args.get_mut("applicationNumber") {
                *value = PatentId::kr_application(value)?.number;
            }
            Client::new(fresh)?.call(op, &product, &args)?
        }
        Command::Auth {
            action: cli::Auth::Status,
        } => {
            let key = config::credential()?;
            return Ok(output::local(
                "auth status",
                json!({"provider":"kipris", "configured": key.is_some(),
                "configured_by": key.map(|key| key.supplied_by), "checked_live":false}),
                Utc::now().timestamp(),
            ));
        }
        Command::Index { action } => {
            let (command, record) = match action {
                cli::Index::Build {
                    src,
                    out,
                    threads,
                    level,
                } => (
                    "index build",
                    index::build(&src, &out, threads.into(), level)?,
                ),
                cli::Index::Pull { full } => ("index pull", index::pull(full)?),
                cli::Index::Fetch { what, dir } => {
                    ("index fetch", distribution::fetch(what, dir.as_deref())?)
                }
                cli::Index::Status => ("index status", index::status()?),
            };
            return Ok(output::local(command, record, Utc::now().timestamp()));
        }
        Command::Check(args) => {
            let (command, record) = match &args.action {
                Some(action) => check::saved(action)?,
                None => ("check", check::run(&args)?),
            };
            let complete = record["complete"] != false;
            let mut answer = output::local(command, record, Utc::now().timestamp());
            answer["complete"] = json!(complete);
            return Ok(answer);
        }
        Command::Draft { action } => {
            let (command, record) = draft::run(action)?;
            return Ok(output::local(command, record, Utc::now().timestamp()));
        }
        Command::Intake(args) => {
            return Ok(output::local(
                "intake",
                intake::run(&args)?,
                Utc::now().timestamp(),
            ));
        }
        Command::Cache { action } => {
            let cache = cache::Cache::open(&config::cache_path()?)?;
            let now = Utc::now().timestamp();
            let (command, record) = match action {
                cli::Cache::Stats => ("cache stats", cache.stats(now)?),
                cli::Cache::Clear => ("cache clear", json!({"removed":cache.clear()?})),
            };
            return Ok(output::local(command, record, now));
        }
    };
    Ok(output::answer(answer))
}

fn main() -> ExitCode {
    let (status, output, compact, yaml) = match Cli::try_parse() {
        Ok(cli) => {
            let compact = cli.json || !io::stdout().is_terminal();
            let yaml = cli.yaml;
            match run(cli) {
                Ok(value) => (ExitCode::SUCCESS, value, compact, yaml),
                Err(err) => {
                    let code = if err.code == "evidence_verification_failed" {
                        4
                    } else {
                        1
                    };
                    (ExitCode::from(code), output::failure(&err), compact, yaml)
                }
            }
        }
        Err(e) if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) => {
            return if e.print().is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        Err(_) => {
            // Clap diagnostics may contain arbitrary argv, including accidental secrets.
            let error = Error::new(
                "usage_error",
                "Invalid arguments. See patgr --help or the command's --help.",
            );
            let yaml = std::env::args_os()
                .skip(1)
                .take_while(|a| a != "--")
                .any(|a| a == "--yaml");
            (ExitCode::from(2), output::failure(&error), true, yaml)
        }
    };
    if output::emit(&output, compact, yaml).is_err() {
        return ExitCode::FAILURE;
    }
    status
}
