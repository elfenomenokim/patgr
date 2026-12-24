use clap::{
    builder::{PossibleValue, PossibleValuesParser},
    Args, Parser, Subcommand,
};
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
    /// Build, download or inspect US claims and prior-art indexes
    Index {
        #[command(subcommand)]
        action: Index,
    },
    /// Inspect or clear the local response cache
    Cache {
        #[command(subcommand)]
        action: Cache,
    },
    /// Prior-art evidence chart for an idea, claim set or repo (informational, not clearance)
    ///
    /// "complete": false names what could not be searched; if nothing could be, it is an error
    #[command(args_conflicts_with_subcommands = true)]
    Check(Box<CheckArgs>),
    /// Extract editable observations from repository code without running the code
    Intake(IntakeArgs),
    /// Prepare and review a confidential Korean patent draft with local step packets
    Draft {
        #[command(subcommand)]
        action: crate::draft::Action,
    },
}

#[derive(Args)]
pub struct IntakeArgs {
    /// Repository root to inspect, read-only
    #[arg(value_name = "DIR")]
    pub repo: PathBuf,
    /// Include repo-relative paths matching this glob (repeatable; default: all supported inputs)
    #[arg(long, value_name = "GLOB")]
    pub include: Vec<String>,
    /// Exclude repo-relative paths matching this glob (repeatable; overrides include)
    #[arg(long, value_name = "GLOB")]
    pub exclude: Vec<String>,
    /// Optional wording via the configured local LLM runtime (none by default)
    #[arg(long, value_enum, default_value = "none")]
    pub llm: LlmMode,
    /// Print the local plan without sending any LLM request, even with --llm auto
    #[arg(long)]
    pub plan_only: bool,
}

#[derive(Args)]
pub struct CheckArgs {
    /// Idea text file, split into sentences
    #[arg(long, value_name = "FILE", conflicts_with_all = ["claims", "repo"])]
    pub idea: Option<PathBuf>,
    /// Numbered claim set file; independent claims are split into elements
    #[arg(long, value_name = "FILE", conflicts_with_all = ["idea", "repo"])]
    pub claims: Option<PathBuf>,
    /// Repository directory, read-only; rank code-derived features with hashed source spans
    #[arg(long, value_name = "DIR", conflicts_with_all = ["idea", "claims"])]
    pub repo: Option<PathBuf>,
    /// Include repo-relative paths matching this glob (repeatable)
    #[arg(
        long,
        value_name = "GLOB",
        requires = "repo",
        conflicts_with = "elements"
    )]
    pub include: Vec<String>,
    /// Exclude repo-relative paths matching this glob (repeatable; overrides include)
    #[arg(
        long,
        value_name = "GLOB",
        requires = "repo",
        conflicts_with = "elements"
    )]
    pub exclude: Vec<String>,
    /// Optional feature wording via the configured LLM runtime; plans and offline checks never send
    #[arg(
        long,
        value_enum,
        default_value = "none",
        requires = "repo",
        conflicts_with = "elements"
    )]
    pub llm: LlmMode,
    /// Edited element list (JSON from --plan-only) that replaces the deterministic split
    #[arg(long, value_name = "FILE")]
    pub elements: Option<PathBuf>,
    /// Print the editable element list and stop before retrieval
    #[arg(long)]
    pub plan_only: bool,
    /// Read claims and dates only from the local index folder; no HTTP index or Google
    #[arg(long)]
    pub offline: bool,
    /// Idea or priority date (YYYY-MM-DD); candidates must be published before it
    #[arg(long, alias = "as-of", value_name = "DATE")]
    pub date: Option<String>,
    /// Prior-art lane: US (local BM25), KR (KIPRIS word search), ALL (both, interleaved per element). European patents (EP) cannot be searched and are refused
    // EP is accepted only to be refused with a reason instead of the generic usage error.
    #[arg(long, value_parser = PossibleValuesParser::new([
        PossibleValue::new("US"),
        PossibleValue::new("KR"),
        PossibleValue::new("ALL"),
        PossibleValue::new("EP").hide(true),
    ]), default_value = "US")]
    pub jurisdiction: String,
    /// Local BM25 index folder (default: PATGR_PRIOR_ART_INDEX or prior_art_index in config.toml); without one, retrieval is none
    #[arg(long, value_name = "DIR")]
    pub index: Option<PathBuf>,
    /// Eligible candidates kept per element (after the date cutoff)
    #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u16).range(1..=200))]
    pub top: u16,
    /// Eligible candidates per element whose claims are fetched for quote and passage checks
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u16).range(0..=50))]
    pub verify_top: u16,
    /// Include a patent ID supplied by the user, independently of search rank (repeatable)
    #[arg(long = "reference", value_name = "ID", conflicts_with = "plan_only")]
    pub references: Vec<String>,
    /// Write the chart JSON to FILE
    #[arg(long, value_name = "FILE")]
    pub out: Option<PathBuf>,
    /// Write the markdown report to FILE
    #[arg(long, value_name = "FILE")]
    pub report: Option<PathBuf>,
    #[command(subcommand)]
    pub action: Option<CheckAction>,
}

#[derive(Subcommand)]
pub enum CheckAction {
    /// Replay saved source IDs, dates, quotes and findings without any provider calls
    Verify {
        file: PathBuf,
        /// Accepted for clarity; verification is always offline
        #[arg(long)]
        offline: bool,
    },
    /// Export a saved evidence report as Markdown or CSV
    Export {
        file: PathBuf,
        #[arg(long, value_enum)]
        format: CheckFormat,
        /// Write the export to FILE instead of returning it in record.content
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum CheckFormat {
    Md,
    Csv,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum LlmMode {
    None,
    Auto,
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
    /// Install verified index components from Hugging Face (rerun to resume)
    Fetch {
        #[arg(
            long,
            value_enum,
            value_delimiter = ',',
            default_value = "bm25,citations"
        )]
        what: Vec<IndexComponent>,
        #[arg(long, value_name = "PATH")]
        dir: Option<PathBuf>,
    },
    /// Show installed BM25, citations and claims indexes
    Status,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum)]
pub enum IndexComponent {
    Bm25,
    Citations,
    Claims,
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
