//! What each command does, between the argument parser and the browser.

use std::io::{IsTerminal, Read, Write};

use anyhow::{Context, Result, bail};
use clap::CommandFactory;
use serde::Serialize;

use crate::{
    browser,
    cli::{
        AttachmentsCommand, Cli, Command, DocsArgs, DraftsCommand, EntryArgs, ReuseCommand,
        SourceArgs, TargetArgs, WriteCommand,
    },
    context,
    data::{
        AttachmentSource, CompetencyGoalReference, DeleteDocumentationResult, DocumentationStatus,
        DocumentationTarget, DocumentationUpdatePreview, DocumentationWritePreview,
        DraftDeleteResult, DraftWriteResult, RequestApprovalResult, SubmitDocumentationResult,
        UpdateDocumentationResult,
    },
    drafts::DraftStore,
    paths, reuse, text,
};

const SUBMIT_WARNING: &str = "Preview only; no page was opened. --confirm opens the new-documentation form, which creates a draft on Fagbrev.io even if a later step fails.";
const UPDATE_WARNING: &str = "Preview only; no page was opened. --confirm saves only if the document still has this updated_at.";
const DELETE_WARNING: &str = "Preview only; no page was opened. --confirm deletes only a draft that still has this updated_at, and reports unsupported if the page has no delete button.";
const APPROVAL_WARNING: &str = "Preview only; no page was opened. --confirm clicks Send inn if the document still holds exactly this title, text and goal.";

/// What a command prints: JSON, and for some commands a version for people.
pub struct Output {
    pub json: String,
    pub text: Option<String>,
}

/// Run a command and return what to print.
pub async fn run(command: Command) -> Result<Output> {
    match command {
        Command::Login => login().await,
        Command::Logout { yes } => logout(yes),
        Command::Status => show(browser::dashboard_overview().await?, text::dashboard),
        Command::Goals {
            goal,
            delmal,
            all_delmal,
            missing,
        } => goals(goal, delmal, all_delmal, missing).await,
        Command::Tasks { task: Some(task) } => {
            show(browser::get_half_year_task(task).await?, text::task)
        }
        Command::Tasks { task: None } => show(browser::list_half_year_tasks().await?, |tasks| {
            text::tasks(tasks)
        }),
        Command::Docs(args) => docs(args).await,
        Command::Feedback { id, number } => feedback(id, number).await,
        Command::Conversations => show(browser::list_conversations().await?, |list| {
            text::conversations(list)
        }),
        Command::Training => show(browser::list_training_days().await?, |days| {
            text::training(days)
        }),
        Command::Completions { shell } => completions(shell),
        Command::Attachments(command) => attachments(command).await,
        Command::Context {
            goal,
            docs,
            max,
            content,
        } => json(
            &context::build(context::ContextRequest {
                goal_number: goal,
                document_ids: (!docs.is_empty()).then_some(docs),
                max_documents: Some(max),
                include_document_content: content,
            })
            .await?,
        ),
        Command::Reuse(command) => reuse(command).await,
        Command::Drafts(command) => drafts(command).await,
        Command::Write(command) => write(command).await,
        Command::Inspect { page } => json(&browser::inspect(page).await?),
    }
}

fn json<T: Serialize>(value: &T) -> Result<Output> {
    Ok(Output {
        json: serde_json::to_string_pretty(value).context("could not encode the result")?,
        text: None,
    })
}

fn show<T: Serialize>(value: T, text: impl Fn(&T) -> String) -> Result<Output> {
    Ok(Output {
        text: Some(text(&value)),
        ..json(&value)?
    })
}

async fn goals(
    goal: Option<u8>,
    delmal: Option<u16>,
    all_delmal: bool,
    missing: bool,
) -> Result<Output> {
    match (goal, delmal) {
        (Some(goal), Some(delmal)) => show(browser::get_delmal(goal, delmal).await?, |item| {
            text::delmal(std::slice::from_ref(item))
        }),
        (Some(goal), None) => show(browser::competency_goal(goal).await?, text::goal),
        (None, _) if all_delmal => {
            let mut delmal = browser::list_delmal(None).await?;
            delmal.retain(|item| !missing || item.status_count == Some(0));
            show(delmal, |delmal| text::delmal(delmal))
        }
        (None, _) => {
            let mut goals = browser::list_competency_goals().await?;
            goals.retain(|goal| !missing || goal.status_count == 0);
            show(goals, |goals| text::goals(goals))
        }
    }
}

async fn feedback(id: Option<String>, number: Option<u32>) -> Result<Output> {
    match (id, number) {
        (None, _) => show(browser::list_pending_feedback().await?, |documents| {
            text::pending_feedback(documents)
        }),
        (Some(id), None) => show(browser::list_feedback(&id).await?, |entries| {
            text::feedback(entries)
        }),
        (Some(id), Some(number)) => show(browser::get_feedback(&id, number).await?, |entry| {
            text::feedback(std::slice::from_ref(entry))
        }),
    }
}

fn completions(shell: clap_complete::Shell) -> Result<Output> {
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), "fagbrev", &mut script);
    let script = String::from_utf8(script).context("the completion script is not UTF-8")?;
    Ok(Output {
        text: None,
        json: script.trim_end().to_string(),
    })
}

async fn login() -> Result<Output> {
    eprintln!(
        "Log in to Fagbrev.io in the browser window that opens. Your password stays in that window."
    );
    show(browser::login().await?, text::dashboard)
}

fn logout(yes: bool) -> Result<Output> {
    let profile = paths::profile_dir()?;
    let removed = profile.exists();
    if removed {
        if !yes {
            if !std::io::stdin().is_terminal() {
                bail!("logout removes the saved login; pass --yes to do it");
            }
            eprint!("Remove the saved login at {}? [y/N] ", profile.display());
            std::io::stderr().flush()?;
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if !answer.trim().eq_ignore_ascii_case("y") {
                bail!("kept the saved login");
            }
        }
        std::fs::remove_dir_all(&profile)
            .with_context(|| format!("could not remove {}", profile.display()))?;
    }
    json(&serde_json::json!({ "removed": removed }))
}

async fn docs(args: DocsArgs) -> Result<Output> {
    let Some(id) = args.id else {
        let page =
            browser::list_documentation(args.page, args.size, args.query, args.status).await?;
        return show(page, text::documentation);
    };
    let mut record = browser::get_documentation(&id).await?;
    if !args.html {
        record.content_html = None;
    }
    show(record, text::document)
}

impl SourceArgs {
    fn source(self) -> Result<AttachmentSource> {
        Ok(match (self.doc, self.feedback, self.goal, self.delmal) {
            (Some(document_id), Some(feedback_ordinal), _, _) => AttachmentSource::Feedback {
                document_id,
                feedback_ordinal,
            },
            (Some(document_id), None, _, _) => AttachmentSource::Documentation { document_id },
            (None, _, Some(goal_number), Some(delmal_number)) => AttachmentSource::Delmal {
                goal_number,
                delmal_number,
            },
            (None, _, Some(goal_number), None) => AttachmentSource::CompetencyGoal { goal_number },
            (None, _, None, _) => bail!("pass --doc or --goal"),
        })
    }
}

async fn attachments(command: AttachmentsCommand) -> Result<Output> {
    match command {
        AttachmentsCommand::List { source } => {
            json(&browser::list_attachments(source.source()?).await?)
        }
        AttachmentsCommand::Download {
            source,
            number,
            output,
            overwrite,
        } => {
            let output = std::path::absolute(&output)
                .with_context(|| format!("{} is not a usable path", output.display()))?;
            let output = output.to_str().context("the output path is not UTF-8")?;
            json(&browser::download_attachment(source.source()?, number, output, overwrite).await?)
        }
    }
}

impl TargetArgs {
    /// The target with its titles, which text matching needs.
    async fn with_titles(&self) -> Result<DocumentationTarget> {
        let goal = browser::competency_goal(self.goal).await?;
        let delmal = self
            .delmal
            .map(|number| {
                goal.delmal
                    .into_iter()
                    .find(|item| item.number == Some(number))
                    .with_context(|| format!("goal {} has no delmål {number}", self.goal))
            })
            .transpose()?;
        Ok(DocumentationTarget {
            competency_goal: Some(CompetencyGoalReference {
                number: self.goal,
                title: goal.title,
                id: None,
            }),
            delmal,
        })
    }
}

fn goal_target(goal: u8) -> DocumentationTarget {
    DocumentationTarget {
        competency_goal: Some(CompetencyGoalReference {
            number: goal,
            title: None,
            id: None,
        }),
        delmal: None,
    }
}

async fn reuse(command: ReuseCommand) -> Result<Output> {
    match command {
        ReuseCommand::Find {
            target,
            query,
            docs,
            status,
            limit,
        } => json(
            &reuse::find_reusable_content(
                target.with_titles().await?,
                query,
                (!docs.is_empty()).then_some(docs),
                status,
                limit,
            )
            .await?,
        ),
        ReuseCommand::Template {
            target,
            title,
            docs,
            notes,
        } => json(
            &reuse::make_documentation_template(target.with_titles().await?, title, docs, notes)
                .await?,
        ),
    }
}

/// Read text from a file, or from stdin for `-`.
fn read_content(path: &str) -> Result<String> {
    if path != "-" {
        return std::fs::read_to_string(path).with_context(|| format!("could not read {path}"));
    }
    let mut content = String::new();
    std::io::stdin()
        .read_to_string(&mut content)
        .context("could not read the text from stdin")?;
    Ok(content)
}

async fn drafts(command: DraftsCommand) -> Result<Output> {
    let store = DraftStore::from_app_data()?;
    match command {
        DraftsCommand::List { limit } => show(store.list(limit)?, |drafts| text::drafts(drafts)),
        DraftsCommand::Show { id } => json(&store.get(&id)?),
        DraftsCommand::Save {
            id,
            version,
            title,
            content_file,
            target,
            docs,
        } => {
            let content = read_content(&content_file)?;
            // Only a delmål needs the site: its title makes the number readable later.
            let target = if target.delmal.is_some() {
                target.with_titles().await?
            } else {
                goal_target(target.goal)
            };
            let (outcome, draft) = match (id, version) {
                (Some(id), Some(version)) => (
                    "updated",
                    store.update(&id, title, content, target, docs, version)?,
                ),
                _ => ("created", store.create(title, content, target, docs)?),
            };
            json(&DraftWriteResult {
                outcome: outcome.to_string(),
                local_only: true,
                draft,
                message: "Saved on this machine; nothing was sent to Fagbrev.io.".to_string(),
            })
        }
        DraftsCommand::Delete { id } => {
            store.delete(&id)?;
            json(&DraftDeleteResult {
                outcome: "deleted".to_string(),
                draft_id: id,
                local_only: true,
                deleted: true,
                message: "Deleted from this machine; Fagbrev.io was not contacted.".to_string(),
            })
        }
    }
}

struct Entry {
    title: String,
    content: String,
    target: Option<DocumentationTarget>,
}

impl Entry {
    fn required_target(&self) -> Result<&DocumentationTarget> {
        self.target.as_ref().context("pass --goal")
    }
}

impl EntryArgs {
    fn load(self, store: impl FnOnce() -> Result<DraftStore>) -> Result<Entry> {
        let entry = if let Some(id) = &self.draft {
            let draft = store()?.get(id)?;
            Entry {
                title: draft.title,
                content: draft.content,
                target: Some(draft.target),
            }
        } else {
            Entry {
                title: self.title.context("pass --title or --draft")?,
                content: read_content(
                    self.content_file
                        .as_deref()
                        .context("pass --content-file or --draft")?,
                )?,
                target: self.goal.map(goal_target),
            }
        };
        if entry.title.trim().is_empty() {
            bail!("the title is empty");
        }
        if entry.content.trim().is_empty() {
            bail!("the text is empty");
        }
        if let Some(target) = &entry.target {
            browser::validate_documentation_target(target)?;
            if target.delmal.is_some() {
                bail!(
                    "writing to a delmål is not supported: its selection cannot be verified; nothing was changed"
                );
            }
        }
        Ok(entry)
    }
}

async fn write(command: WriteCommand) -> Result<Output> {
    match command {
        WriteCommand::Submit { entry, confirm } => submit(entry, confirm).await,
        WriteCommand::Update {
            id,
            entry,
            updated_at,
            confirm,
        } => update(id, entry, updated_at, confirm).await,
        WriteCommand::Delete {
            id,
            updated_at,
            confirm,
        } => delete(id, updated_at, confirm).await,
        WriteCommand::RequestApproval { id, entry, confirm } => {
            request_approval(id, entry, confirm).await
        }
    }
}

async fn submit(entry: EntryArgs, confirm: bool) -> Result<Output> {
    let entry = entry.load(DraftStore::from_app_data)?;
    let target = entry.required_target()?;
    let preview = DocumentationWritePreview {
        operation: "submit".to_string(),
        confirmation_required: !confirm,
        would_mutate: true,
        title: entry.title.clone(),
        content: entry.content.clone(),
        target: target.clone(),
        warning: SUBMIT_WARNING.to_string(),
    };
    if !confirm {
        return json(&SubmitDocumentationResult {
            outcome: "confirmation_required".to_string(),
            confirmation_required: true,
            mutated: false,
            preview: Some(preview),
            record: None,
            message: None,
        });
    }
    let record = browser::submit_documentation(&entry.title, &entry.content, target, confirm)
        .await
        .context("could not create the document")?;
    json(&SubmitDocumentationResult {
        outcome: "saved".to_string(),
        confirmation_required: false,
        mutated: true,
        preview: None,
        record: Some(record),
        message: Some("Saved, and checked on a freshly opened page.".to_string()),
    })
}

async fn update(id: String, entry: EntryArgs, updated_at: String, confirm: bool) -> Result<Output> {
    let entry = entry.load(DraftStore::from_app_data)?;
    browser::validate_documentation_id(&id)?;
    if updated_at.trim().is_empty() {
        bail!("--updated-at is empty");
    }
    if !confirm {
        return json(&UpdateDocumentationResult {
            outcome: "confirmation_required".to_string(),
            confirmation_required: true,
            mutated: false,
            preview: Some(DocumentationUpdatePreview {
                operation: "update".to_string(),
                confirmation_required: true,
                would_mutate: true,
                document_id: id,
                title: entry.title,
                content: entry.content,
                replacement_target: entry.target,
                expected_updated_at: updated_at,
                warning: UPDATE_WARNING.to_string(),
            }),
            record: None,
            message: None,
        });
    }
    let record = browser::update_documentation(
        &id,
        &entry.title,
        &entry.content,
        entry.target.as_ref(),
        &updated_at,
        confirm,
    )
    .await
    .context("could not update the document")?;
    json(&UpdateDocumentationResult {
        outcome: "updated".to_string(),
        confirmation_required: false,
        mutated: true,
        preview: None,
        record: Some(record),
        message: Some("Saved, and checked on a freshly opened page.".to_string()),
    })
}

async fn delete(id: String, updated_at: String, confirm: bool) -> Result<Output> {
    browser::validate_documentation_id(&id)?;
    if updated_at.trim().is_empty() {
        bail!("--updated-at is empty");
    }
    if !confirm {
        return json(&DeleteDocumentationResult {
            outcome: "confirmation_required".to_string(),
            confirmation_required: true,
            would_mutate: true,
            mutated: false,
            document_id: id,
            expected_status: DocumentationStatus::Draft,
            expected_updated_at: updated_at,
            status: None,
            message: DELETE_WARNING.to_string(),
        });
    }
    json(
        &browser::delete_documentation(&id, DocumentationStatus::Draft, &updated_at, confirm)
            .await
            .context("could not delete the document")?,
    )
}

async fn request_approval(id: String, entry: EntryArgs, confirm: bool) -> Result<Output> {
    let entry = entry.load(DraftStore::from_app_data)?;
    let target = entry.required_target()?;
    browser::validate_documentation_id(&id)?;
    if !confirm {
        return json(&RequestApprovalResult {
            outcome: "confirmation_required".to_string(),
            confirmation_required: true,
            would_mutate: true,
            mutated: false,
            document_id: id,
            url: None,
            status: None,
            message: APPROVAL_WARNING.to_string(),
        });
    }
    json(
        &browser::request_approval(&id, &entry.title, &entry.content, target, confirm)
            .await
            .context("could not send the document in for approval")?,
    )
}
