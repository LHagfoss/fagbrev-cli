//! What a person at a terminal sees instead of JSON.

use crate::data::{
    CompetencyGoal, CompetencyGoalDetails, Conversation, DashboardOverview, Delmal,
    DocumentFeedback, DocumentationPage, DocumentationRecord, DocumentationStatus, FeedbackRecord,
    HalfYearTask, LocalDraftSummary, TrainingDay,
};

/// Left-aligned columns, two spaces apart.
fn table<const N: usize>(rows: &[[String; N]]) -> String {
    let widths: [usize; N] = std::array::from_fn(|column| {
        rows.iter()
            .map(|row| row[column].chars().count())
            .max()
            .unwrap_or(0)
    });
    let lines = rows.iter().map(|row| {
        let cells = row
            .iter()
            .zip(widths)
            .map(|(cell, width)| format!("{cell:<width$}"));
        cells.collect::<Vec<_>>().join("  ").trim_end().to_string()
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn or_none(list: String, none: &str) -> String {
    if list.is_empty() {
        none.to_string()
    } else {
        list
    }
}

fn indent(text: &str) -> String {
    text.lines()
        .map(|line| format!("  {line}").trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn blocks(blocks: impl IntoIterator<Item = String>) -> String {
    blocks
        .into_iter()
        .filter(|block| !block.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `parts` that have text, joined on one line.
fn line<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn section(heading: &str, body: &str) -> String {
    if body.is_empty() {
        return String::new();
    }
    format!("{heading}\n{}", indent(body))
}

fn opt(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or_default()
}

fn status(status: DocumentationStatus) -> &'static str {
    match status {
        DocumentationStatus::Draft => "draft",
        DocumentationStatus::Submitted => "submitted",
        DocumentationStatus::InReview => "in review",
        DocumentationStatus::NeedsCorrection => "needs correction",
        DocumentationStatus::Approved => "approved",
        DocumentationStatus::Rejected => "rejected",
        DocumentationStatus::Unknown => "unknown",
    }
}

fn count(value: Option<u32>) -> String {
    value.map_or_else(|| "?".to_string(), |value| value.to_string())
}

pub fn dashboard(overview: &DashboardOverview) -> String {
    let progress = overview
        .progress_percent
        .map(|percent| format!("{percent}% of the apprenticeship has passed"));
    let counts = [
        (overview.approved, "approved"),
        (overview.needs_correction, "to correct"),
        (overview.in_review, "in review"),
    ]
    .into_iter()
    .filter_map(|(number, label)| Some(format!("{} {label}", number?)))
    .collect::<Vec<_>>()
    .join(", ");
    let waiting = overview.waiting.iter().map(|item| item.text.as_str());
    let upcoming = overview
        .upcoming
        .iter()
        .map(|item| line([item.title.as_str(), opt(&item.when)]));
    blocks([
        progress.unwrap_or_default(),
        section("Documentation", &counts),
        section("Waiting for you", &waiting.collect::<Vec<_>>().join("\n")),
        section("Coming up", &upcoming.collect::<Vec<_>>().join("\n")),
    ])
}

pub fn goals(goals: &[CompetencyGoal]) -> String {
    let rows = goals.iter().map(|goal| {
        [
            format!("{:>2}", goal.number),
            documents(Some(goal.status_count)),
            goal.title.clone(),
        ]
    });
    or_none(table(&rows.collect::<Vec<_>>()), "No goals.")
}

fn documents(number: Option<u32>) -> String {
    match number {
        Some(0) => "-".to_string(),
        Some(1) => "1 doc".to_string(),
        number => format!("{} docs", count(number)),
    }
}

pub fn delmal(delmal: &[Delmal]) -> String {
    let rows = delmal.iter().map(|item| {
        let number = item
            .number
            .map_or_else(String::new, |number| format!(".{number}"));
        [
            format!("{:>2}{number}", item.goal_number),
            documents(item.status_count),
            item.title.clone(),
        ]
    });
    or_none(table(&rows.collect::<Vec<_>>()), "No delmål.")
}

pub fn goal(goal: &CompetencyGoalDetails) -> String {
    blocks([
        format!("{}. {}", goal.number, opt(&goal.title)),
        documents(goal.status_count).replace('-', "No documentation yet"),
        opt(&goal.description).to_string(),
        if goal.delmal.is_empty() {
            String::new()
        } else {
            section("Delmål", &delmal(&goal.delmal))
        },
    ])
}

pub fn tasks(tasks: &[HalfYearTask]) -> String {
    let rows = tasks.iter().map(|task| {
        [
            task.ordinal.to_string(),
            documents(task.documentation_count),
            task.title.clone(),
        ]
    });
    table(&rows.collect::<Vec<_>>())
}

pub fn task(task: &HalfYearTask) -> String {
    blocks([
        format!("{}. {}", task.ordinal, task.title),
        documents(task.documentation_count).replace('-', "No documentation yet"),
        opt(&task.task_text).to_string(),
    ])
}

pub fn documentation(page: &DocumentationPage) -> String {
    let rows = page.items.iter().map(|record| {
        [
            opt(&record.id).to_string(),
            status(record.status).to_string(),
            opt(&record.updated_at).to_string(),
            opt(&record.title).to_string(),
        ]
    });
    let more = page
        .total
        .filter(|total| *total > page.page * page.page_size);
    blocks([
        or_none(table(&rows.collect::<Vec<_>>()), "No documents."),
        more.map_or_else(String::new, |total| {
            format!("{total} in all; --page {} shows more", page.page + 1)
        }),
    ])
}

pub fn document(record: &DocumentationRecord) -> String {
    let goals = record.target_summary.iter().flat_map(|target| {
        target
            .competency_goals
            .iter()
            .map(|goal| format!("{}. {}", goal.number, opt(&goal.title)))
    });
    let files = record
        .attachments
        .iter()
        .map(|file| format!("{}. {}", file.ordinal, opt(&file.name)));
    blocks([
        opt(&record.title).to_string(),
        line([
            status(record.status),
            opt(&record.updated_at),
            opt(&record.url),
        ]),
        opt(&record.content).to_string(),
        section("Goals", &goals.collect::<Vec<_>>().join("\n")),
        section("Attachments", &files.collect::<Vec<_>>().join("\n")),
        if record.feedback.is_empty() {
            String::new()
        } else {
            section("Feedback", &feedback(&record.feedback))
        },
    ])
}

pub fn feedback(entries: &[FeedbackRecord]) -> String {
    let entries = entries.iter().map(|entry| {
        let heading = line([
            opt(&entry.author),
            opt(&entry.timestamp),
            entry.status.map(status).unwrap_or_default(),
        ]);
        let files = match entry.attachments.len() {
            0 => String::new(),
            number => format!("\n  ({number} attached)"),
        };
        format!(
            "{}. {heading}\n{}{files}",
            entry.ordinal,
            indent(&entry.text)
        )
    });
    or_none(blocks(entries), "No feedback.")
}

pub fn pending_feedback(documents: &[DocumentFeedback]) -> String {
    let documents = documents.iter().map(|document| {
        section(
            &line([opt(&document.title), document.url.as_str()]),
            &feedback(&document.feedback),
        )
    });
    or_none(blocks(documents), "Nothing to correct.")
}

pub fn conversations(conversations: &[Conversation]) -> String {
    let rows = conversations.iter().map(|item| {
        [
            opt(&item.when).to_string(),
            opt(&item.title).to_string(),
            item.labels.join(", "),
        ]
    });
    or_none(table(&rows.collect::<Vec<_>>()), "No conversations.")
}

pub fn training(days: &[TrainingDay]) -> String {
    let rows = days.iter().map(|day| {
        [
            opt(&day.when).to_string(),
            opt(&day.status).to_string(),
            day.title.clone(),
        ]
    });
    or_none(table(&rows.collect::<Vec<_>>()), "No training days.")
}

pub fn drafts(drafts: &[LocalDraftSummary]) -> String {
    let rows = drafts.iter().map(|draft| {
        let goal = draft.target.competency_goal.as_ref();
        [
            draft.draft_id.clone(),
            goal.map_or_else(String::new, |goal| format!("goal {}", goal.number)),
            draft.title.clone(),
        ]
    });
    or_none(table(&rows.collect::<Vec<_>>()), "No drafts.")
}

/// Text from the site must not be able to steer the terminal.
pub fn printable(text: &str) -> String {
    text.chars()
        .filter(|character| matches!(character, '\n' | '\t') || !character.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_line_up_with_norwegian_letters() {
        let rows = [["må", "a"], ["rett", "b"]].map(|row| row.map(str::to_string));
        assert_eq!(table(&rows), "må    a\nrett  b");
    }

    #[test]
    fn missing_dashboard_numbers_are_left_out() {
        let overview = DashboardOverview {
            progress_percent: Some(40),
            approved: Some(3),
            ..DashboardOverview::default()
        };
        assert_eq!(
            dashboard(&overview),
            "40% of the apprenticeship has passed\n\nDocumentation\n  3 approved"
        );
    }

    #[test]
    fn feedback_keeps_its_lines() {
        let entry = FeedbackRecord {
            ordinal: 1,
            document_id: "doc1".to_string(),
            status: Some(DocumentationStatus::NeedsCorrection),
            author: Some("Kari Nordmann".to_string()),
            timestamp: None,
            text: "Se på:\n1. Kilder".to_string(),
            attachments: vec![],
        };
        assert_eq!(
            feedback(&[entry]),
            "1. Kari Nordmann · needs correction\n  Se på:\n  1. Kilder"
        );
        assert_eq!(feedback(&[]), "No feedback.");
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        assert_eq!(printable("a\u{1b}[31mb\r\n"), "a[31mb\n");
    }
}
