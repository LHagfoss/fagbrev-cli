use clap::{Args, Parser, Subcommand};

use crate::{
    browser::{InspectPage, parse_document_id},
    data::DocumentationStatus,
};

#[derive(Debug, Parser)]
#[command(
    name = "fagbrev",
    version,
    about = "Read and write your Fagbrev.io apprenticeship from the terminal",
    long_about = "Read and write your Fagbrev.io apprenticeship from the terminal.\n\n\
        In a terminal the result is text. Piped, or with --json, it is JSON.\n\
        Commands under `write` only preview until --confirm.",
    after_help = "Examples:\n  \
        fagbrev status                 what is waiting for you\n  \
        fagbrev feedback               what to correct\n  \
        fagbrev goals --missing        goals without documentation\n  \
        fagbrev docs --query docker    search your documentation\n\n\
        Exit codes: 0 ok, 1 failed, 2 wrong usage, 3 not logged in."
)]
pub struct Cli {
    /// Print JSON in a terminal too
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Log in to Fagbrev.io in a browser window
    Login,
    /// Remove the saved login
    Logout {
        /// Remove it without asking
        #[arg(long)]
        yes: bool,
    },
    /// Show progress, document counts and what is waiting
    Status,
    /// List the 21 competency goals, or show one with its delmål
    Goals {
        /// Goal number
        #[arg(value_parser = clap::value_parser!(u8).range(1..=21))]
        goal: Option<u8>,
        /// Show only this delmål
        #[arg(long, requires = "goal", value_parser = clap::value_parser!(u16).range(1..))]
        delmal: Option<u16>,
        /// List the delmål of every goal
        #[arg(long, conflicts_with = "goal")]
        all_delmal: bool,
        /// Only those without documentation
        #[arg(long, conflicts_with = "goal")]
        missing: bool,
    },
    /// List the six half-year tasks, or show one
    Tasks {
        /// Task number
        #[arg(value_parser = clap::value_parser!(u8).range(1..=6))]
        task: Option<u8>,
    },
    /// List documentation, or show one document
    Docs(DocsArgs),
    /// Show what to correct, or the feedback on one document
    Feedback {
        /// Document ID or link; without it, every document that needs correction
        #[arg(value_parser = parse_document_id)]
        id: Option<String>,
        /// Show only this entry (1 is the newest)
        number: Option<u32>,
    },
    /// List assessment conversations
    Conversations,
    /// List courses and gatherings
    Training,
    /// List or download attachments
    #[command(subcommand)]
    Attachments(AttachmentsCommand),
    /// Show status, documents and optionally a goal in one go
    Context {
        /// Include this goal and its delmål
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=21))]
        goal: Option<u8>,
        /// Include this document (repeatable) instead of the first ones in the list
        #[arg(long = "doc", value_name = "ID", value_parser = parse_document_id)]
        docs: Vec<String>,
        /// How many documents at most
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u32).range(1..=20))]
        max: u32,
        /// Include the text of the --doc documents
        #[arg(long, requires = "docs")]
        content: bool,
    },
    /// Find earlier documentation that fits a goal, or build a template
    #[command(subcommand)]
    Reuse(ReuseCommand),
    /// Work on drafts stored on this machine only
    #[command(subcommand)]
    Drafts(DraftsCommand),
    /// Change documentation on Fagbrev.io (previews until --confirm)
    #[command(subcommand)]
    Write(WriteCommand),
    /// Print a script that completes commands in your shell
    Completions {
        /// Which shell
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Print a page's visible text, for debugging
    Inspect {
        /// Which page
        #[arg(value_enum, default_value = "dashboard")]
        page: InspectPage,
    },
}

#[derive(Debug, Args)]
pub struct DocsArgs {
    /// Document ID or link
    #[arg(value_parser = parse_document_id, conflicts_with_all = ["page", "size", "query", "status"])]
    pub id: Option<String>,
    /// Include the document's HTML
    #[arg(long, requires = "id")]
    pub html: bool,
    /// Page number
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    pub page: u32,
    /// Documents per page: 6, 12, 18, 24, 100 or 200
    #[arg(long, default_value_t = 24)]
    pub size: u32,
    /// Search text
    #[arg(long)]
    pub query: Option<String>,
    /// Only this status
    #[arg(long, value_enum)]
    pub status: Option<DocumentationStatus>,
}

#[derive(Debug, Subcommand)]
pub enum AttachmentsCommand {
    /// List attachments
    List {
        #[command(flatten)]
        source: SourceArgs,
    },
    /// Save one attachment to a file (25 MiB at most)
    Download {
        #[command(flatten)]
        source: SourceArgs,
        /// Attachment number from `attachments list`
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        number: u32,
        /// File to write
        #[arg(long, short)]
        output: std::path::PathBuf,
        /// Replace the file if it exists
        #[arg(long)]
        overwrite: bool,
    },
}

/// Where attachments hang: a document, its feedback, a goal or a delmål.
#[derive(Debug, Args)]
#[group(skip)]
pub struct SourceArgs {
    /// Document ID
    #[arg(
        long,
        value_name = "ID",
        value_parser = parse_document_id,
        required_unless_present = "goal",
        conflicts_with = "goal"
    )]
    pub doc: Option<String>,
    /// This feedback entry on the document
    #[arg(long, requires = "doc", conflicts_with = "goal", value_parser = clap::value_parser!(u32).range(1..))]
    pub feedback: Option<u32>,
    /// Competency goal number
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=21))]
    pub goal: Option<u8>,
    /// This delmål of the goal
    #[arg(long, requires = "goal", conflicts_with = "doc", value_parser = clap::value_parser!(u16).range(1..))]
    pub delmal: Option<u16>,
}

#[derive(Debug, Args)]
pub struct TargetArgs {
    /// Competency goal number
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=21))]
    pub goal: u8,
    /// Delmål number within the goal
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    pub delmal: Option<u16>,
}

#[derive(Debug, Subcommand)]
pub enum ReuseCommand {
    /// Find documentation whose text overlaps a goal
    Find {
        #[command(flatten)]
        target: TargetArgs,
        /// Words that must match too
        #[arg(long)]
        query: Option<String>,
        /// Only look in this document (repeatable)
        #[arg(long = "doc", value_name = "ID", value_parser = parse_document_id)]
        docs: Vec<String>,
        /// Only look in documents with this status
        #[arg(long, value_enum)]
        status: Option<DocumentationStatus>,
        /// How many suggestions at most
        #[arg(long)]
        limit: Option<u32>,
    },
    /// Build a template for a goal; saves nothing
    Template {
        #[command(flatten)]
        target: TargetArgs,
        /// Title of the template
        #[arg(long)]
        title: Option<String>,
        /// Include this document as reference (repeatable)
        #[arg(long = "doc", value_name = "ID", value_parser = parse_document_id)]
        docs: Vec<String>,
        /// Notes to put above the template
        #[arg(long)]
        notes: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum DraftsCommand {
    /// List drafts
    List {
        /// How many at most
        #[arg(long)]
        limit: Option<u32>,
    },
    /// Show one draft
    Show {
        /// Draft ID
        id: String,
    },
    /// Create a draft, or replace one with --id and --version
    Save {
        /// Draft to replace
        #[arg(long, requires = "version")]
        id: Option<String>,
        /// The draft's current version
        #[arg(long, requires = "id")]
        version: Option<u64>,
        /// Title
        #[arg(long)]
        title: String,
        /// File with the text, or - for stdin
        #[arg(long, value_name = "FILE")]
        content_file: String,
        #[command(flatten)]
        target: TargetArgs,
        /// Document the draft builds on (repeatable)
        #[arg(long = "doc", value_name = "ID", value_parser = parse_document_id)]
        docs: Vec<String>,
    },
    /// Delete a draft from this machine
    Delete {
        /// Draft ID
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum WriteCommand {
    /// Create a new document
    Submit {
        #[command(flatten)]
        entry: EntryArgs,
        /// Really create it
        #[arg(long)]
        confirm: bool,
    },
    /// Replace a document's title and text
    Update {
        /// Document ID or link
        #[arg(value_parser = parse_document_id)]
        id: String,
        #[command(flatten)]
        entry: EntryArgs,
        /// The document's exact `updated_at` from `fagbrev docs ID`
        #[arg(long, value_name = "TIMESTAMP")]
        updated_at: String,
        /// Really save it
        #[arg(long)]
        confirm: bool,
    },
    /// Delete a document that is still a draft
    Delete {
        /// Document ID or link
        #[arg(value_parser = parse_document_id)]
        id: String,
        /// The document's exact `updated_at` from `fagbrev docs ID`
        #[arg(long, value_name = "TIMESTAMP")]
        updated_at: String,
        /// Really delete it
        #[arg(long)]
        confirm: bool,
    },
    /// Send a document in for approval, if it still holds exactly this
    RequestApproval {
        /// Document ID or link
        #[arg(value_parser = parse_document_id)]
        id: String,
        #[command(flatten)]
        entry: EntryArgs,
        /// Really send it
        #[arg(long)]
        confirm: bool,
    },
}

/// A document's title, text and goal, given directly or taken from a draft.
#[derive(Debug, Args)]
#[group(skip)]
pub struct EntryArgs {
    /// Take title, text and goal from this local draft
    #[arg(long, value_name = "ID", conflicts_with_all = ["title", "content_file", "goal"])]
    pub draft: Option<String>,
    /// Title
    #[arg(long, required_unless_present = "draft")]
    pub title: Option<String>,
    /// File with the text, or - for stdin
    #[arg(long, value_name = "FILE", required_unless_present = "draft")]
    pub content_file: Option<String>,
    /// Competency goal number (`update` keeps the current goal without it)
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=21))]
    pub goal: Option<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{CommandFactory, error::ErrorKind};

    fn parse(line: &str) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("fagbrev").chain(line.split_whitespace()))
    }

    #[test]
    fn command_tree_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn writes_preview_unless_confirmed() {
        let cli = parse("write submit --title T --content-file - --goal 3").unwrap();
        assert!(matches!(
            cli.command,
            Command::Write(WriteCommand::Submit { confirm: false, .. })
        ));
        let cli = parse("write delete doc1 --updated-at x --confirm").unwrap();
        assert!(matches!(
            cli.command,
            Command::Write(WriteCommand::Delete { confirm: true, .. })
        ));
    }

    #[test]
    fn rejects_values_the_site_does_not_have() {
        for line in [
            "goals 22",
            "goals 0",
            "tasks 7",
            "docs --page 0",
            "docs --status unknown",
            "goals 1 --delmal 0",
            "attachments list",
            "attachments list --doc a --goal 1",
            "attachments list --doc a --delmal 1",
            "attachments list --goal 1 --feedback 1",
            "docs a --query b",
            "docs ../a",
            "goals 1 --missing",
            "drafts save --id a --title T --content-file - --goal 1",
            "write submit --draft a --title T",
            "write submit --title T",
        ] {
            assert!(parse(line).is_err(), "{line} should be refused");
        }
        assert_eq!(
            parse("write update doc1 --draft d").unwrap_err().kind(),
            ErrorKind::MissingRequiredArgument
        );
    }

    #[test]
    fn statuses_use_the_names_the_json_uses() {
        let cli = parse("docs --status needs_correction").unwrap();
        let Command::Docs(args) = cli.command else {
            panic!("expected docs");
        };
        assert_eq!(args.status, Some(DocumentationStatus::NeedsCorrection));
    }
}
