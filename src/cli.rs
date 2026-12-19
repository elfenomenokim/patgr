use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about)]
pub struct Cli {
    /// Emit compact JSON (default when piped)
    #[arg(long, global = true)]
    pub json: bool,
    /// Emit YAML instead of JSON
    #[arg(long, global = true, conflicts_with = "json")]
    pub yaml: bool,
    /// Bypass KIPRIS cache reads and refresh successful responses
    #[arg(long, global = true)]
    pub fresh: bool,
    /// Refresh cached responses, including Google, and skip the patent index
    #[arg(long, global = true)]
    pub refresh: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Search patent and utility-model publications by keyword
    Search {
        query: String,
        #[arg(long, value_parser = ["kipris", "google"])]
        source: Option<String>,
        #[command(flatten)]
        paging: Paging,
    },
    /// Search by applicant name, newest applications first
    Applicant {
        name: String,
        #[command(flatten)]
        paging: Paging,
    },
    /// Show bibliography: KIPRIS for Korea, the patent index then Google for the US
    #[command(visible_alias = "detail")]
    Show { id: String },
    /// Show claims: KIPRIS for Korea, the patent index then Google for the US
    Claims { id: String },
    /// Show provider-reported administrative history and legal events
    Status { id: String },
    /// Show Google Patents citations
    Citations { id: String },
    /// Show international family (phase 2b)
    Family { id: String },
    /// Call a registered product operation and return structured XML
    Call {
        product: String,
        operation: String,
        #[arg(long = "param", value_name = "NAME=VALUE")]
        params: Vec<String>,
    },
    /// Inspect local credential configuration without using quota
    Auth {
        #[command(subcommand)]
        action: Auth,
    },
    /// Build, download or inspect the prebuilt US claims index
    Index {
        #[command(subcommand)]
        action: Index,
    },
    /// Inspect or clear the local response cache
    Cache {
        #[command(subcommand)]
        action: Cache,
    },
}

#[derive(Subcommand)]
pub enum Auth {
    Status,
}

#[derive(Subcommand)]
pub enum Index {
    /// Build an index from a Google Patents Public Data export (gzip JSON lines)
    Build {
        #[arg(long)]
        src: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u16).range(1..=256))]
        threads: u16,
        /// zstd level
        #[arg(long, default_value_t = 12, value_parser = clap::value_parser!(i32).range(1..=19))]
        level: i32,
    },
    /// Download the key file, or with --full the whole index, for local lookups
    Pull {
        #[arg(long)]
        full: bool,
    },
    /// Show the configured index, its version and counts
    Status,
}

#[derive(Subcommand)]
pub enum Cache {
    Stats,
    Clear,
}

#[derive(Args, Clone, Copy)]
pub struct Paging {
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u16).range(1..=500))]
    pub rows: u16,
    /// Word-search page, or 1-based starting row for applicant (legacy docsStart)
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    pub page: u32,
}
