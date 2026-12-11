use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use chromiumoxide::{Page, cdp::browser_protocol::input::InsertTextParams};
use serde::Deserialize;
use tokio::time::sleep;

use crate::attachments::{MAX_ATTACHMENT_BYTES, finalize_download, validate_output_path};
use crate::data::{
    AttachmentDownloadResult, AttachmentList, AttachmentMetadata, AttachmentSource, CompetencyGoal,
    CompetencyGoalDetails, CompetencyGoalReference, Conversation, DashboardOverview,
    DeleteDocumentationResult, Delmal, DocumentationPage, DocumentationRecord, DocumentationStatus,
    DocumentationTarget, DocumentationTargetSummary, FeedbackRecord, HalfYearTask,
    LinkedDocumentationSummary, RequestApprovalResult, TrainingDay, UpcomingItem, WaitingItem,
};
use crate::session::{
    self, PAGE_WAIT, PageSnapshot, open_page, page_snapshot, wait_for, wait_for_stable,
    wait_for_text,
};

const FAGBREV_URL: &str = "https://fagbrev.io/l";
const PLAN_URL: &str = "https://fagbrev.io/l/laereplanmal";
const DOCUMENTATION_URL: &str = "https://fagbrev.io/l/dokumentasjon";
const CONVERSATIONS_URL: &str = "https://fagbrev.io/l/vurderingssamtaler";
const TRAINING_DAYS_URL: &str = "https://fagbrev.io/l/opplaeringsdager";
const LOGIN_WAIT: Duration = Duration::from_secs(10 * 60);
/// How long page data must hold still before it is believed.
const SETTLE: Duration = Duration::from_millis(800);
const DASHBOARD_EMPTY_SETTLE: Duration = Duration::from_secs(3);
/// How long an empty table must stay empty before it is believed.
const EMPTY_SETTLE: Duration = Duration::from_millis(1500);
const DOCUMENTATION_PAGE_SIZES: [u32; 6] = [6, 12, 18, 24, 100, 200];
const HALF_YEAR_TASK_TITLES: [&str; 6] = [
    "Etikk, lovverk og yrkesutøvelse",
    "Kodeferdigheter og metode",
    "Sikkerhet og personvern",
    "Infrastruktur og arkitektur",
    "Design, interaksjon og brukerdialog",
    "Minifagprøve",
];

#[derive(Debug, Clone, Deserialize)]
struct DocumentationRowSnapshot {
    id: Option<String>,
    url: Option<String>,
    title: Option<String>,
    updated_at: Option<String>,
    status_icon: Option<String>,
    status_color: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct DocumentationListSnapshot {
    page_size: Option<u32>,
    total: Option<u32>,
    rows: Vec<DocumentationRowSnapshot>,
}

#[derive(Debug, Clone, Deserialize)]
struct DocumentationTableReadiness {
    has_table: bool,
    linked_rows: u32,
    body_text: String,
}

#[derive(Debug, Clone, Deserialize)]
struct DocumentationDetailSnapshot {
    title: Option<String>,
    status_label: Option<String>,
    updated_at: Option<String>,
    content_text: Option<String>,
    content_html: Option<String>,
    attachments: Vec<AttachmentMetadata>,
    target_text: Option<String>,
    feedback: Vec<FeedbackSnapshot>,
}

#[derive(Debug, Clone, Deserialize)]
struct FeedbackSnapshot {
    status_label: Option<String>,
    status_icon: Option<String>,
    status_color: Option<String>,
    author: Option<String>,
    timestamp: Option<String>,
    text: String,
    #[serde(default)]
    attachments: Vec<AttachmentMetadata>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct HalfYearTaskSnapshot {
    ordinal: u8,
    title: String,
    task_text: Option<String>,
    status_label: Option<String>,
    status_icon: Option<String>,
    status_color: Option<String>,
    documentation_count: Option<u32>,
    linked_documentation: Vec<LinkedDocumentationSummary>,
}

#[derive(Debug, Clone, Deserialize)]
struct UiMutationResult {
    ok: bool,
    #[serde(default)]
    missing: Vec<String>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct DashboardSnapshot {
    url: String,
    text: String,
    /// The learner's own navigation is on the page, so the login is valid.
    signed_in: bool,
    /// `(status query value, number)` from the key-figure links.
    counts: Vec<(String, u32)>,
    upcoming: Vec<UpcomingItem>,
    waiting: Vec<WaitingItem>,
}

const DASHBOARD_JS: &str = r#"() => {
    const normalize = value => (value || '').replace(/\s+/g, ' ').trim();
    const widget = key => document.querySelector(`[data-key="${key}"]`);
    const links = Array.from(document.querySelectorAll('a[href^="/l/dokumentasjon?status="]'));
    const counts = links.map(link => {
        const status = new URL(link.getAttribute('href'), window.location.href).searchParams.get('status');
        const number = normalize(link.innerText).match(/^(\d+)\b/);
        return status && number ? [status, Number(number[1])] : null;
    }).filter(Boolean);
    const upcoming = Array.from(widget('laerling-kommende')?.querySelectorAll('[role="button"]') || []).map(item => {
        const lines = Array.from(item.querySelectorAll('.truncate')).map(line => normalize(line.innerText));
        return { title: lines[0] || null, when: lines[1] || null };
    }).filter(item => item.title);
    const waiting = Array.from(widget('laerling-venter')?.querySelectorAll('a[href^="/l/"]') || []).map(link => ({
        text: (link.innerText || '').split('\n').map(normalize).filter(Boolean).join(' · '),
        url: link.href
    })).filter(item => item.text);
    return {
        url: window.location.href,
        text: document.body ? document.body.innerText : '',
        signed_in: /^\/l(\/|$)/.test(window.location.pathname) && !!document.querySelector('a[href="/l/dokumentasjon"]'),
        counts, upcoming, waiting
    };
}"#;

fn progress_percent(text: &str) -> Option<u8> {
    let (before, _) = text.split_once('%')?;
    let digits = before
        .trim_end()
        .rsplit(|character: char| !character.is_ascii_digit())
        .next()?;
    digits.parse().ok().filter(|percent| *percent <= 100)
}

fn dashboard_overview_from_snapshot(snapshot: DashboardSnapshot) -> DashboardOverview {
    let count = |status: &str| {
        snapshot
            .counts
            .iter()
            .find(|(name, _)| name == status)
            .map(|(_, number)| *number)
    };
    DashboardOverview {
        progress_percent: progress_percent(&snapshot.text),
        needs_correction: count("Må rettes"),
        in_review: count("Sendt"),
        approved: count("Godkjent"),
        upcoming: snapshot.upcoming,
        waiting: snapshot.waiting,
        url: snapshot.url,
    }
}

/// How long this dashboard must hold before it is believed. The key figures
/// start at 0 and the lists start empty, which can also be the real answer.
fn dashboard_settle(snapshot: &DashboardSnapshot) -> Option<Duration> {
    if !snapshot.signed_in {
        return None;
    }
    let loaded = snapshot.counts.iter().any(|(_, number)| *number > 0)
        && !snapshot.upcoming.is_empty()
        && !snapshot.waiting.is_empty();
    Some(if loaded {
        SETTLE
    } else {
        DASHBOARD_EMPTY_SETTLE
    })
}

async fn read_dashboard(page: &Page) -> Result<DashboardOverview> {
    let snapshot = wait_for_stable(
        page,
        "the dashboard",
        PAGE_WAIT,
        DASHBOARD_JS,
        dashboard_settle,
    )
    .await?;
    Ok(dashboard_overview_from_snapshot(snapshot))
}

pub async fn dashboard_overview() -> Result<DashboardOverview> {
    read_dashboard(&open_page(FAGBREV_URL).await?).await
}

/// Let the user log in in a visible window, then keep the saved profile.
pub async fn login() -> Result<DashboardOverview> {
    let page = session::open_window(FAGBREV_URL).await?;
    let deadline = Instant::now() + LOGIN_WAIT;
    let mut failures = 0;
    loop {
        match page.evaluate(DASHBOARD_JS).await {
            Ok(value) => {
                failures = 0;
                if value
                    .into_value::<DashboardSnapshot>()
                    .is_ok_and(|snapshot| snapshot.signed_in)
                {
                    break;
                }
            }
            Err(_) => failures += 1,
        }
        if failures >= 10 {
            bail!("the login window was closed before the login finished");
        }
        if Instant::now() >= deadline {
            bail!("timed out waiting for login; the browser profile was kept");
        }
        sleep(Duration::from_secs(1)).await;
    }
    let overview = read_dashboard(&page).await?;
    // Let Chrome write the new session to the profile before it is closed.
    sleep(Duration::from_secs(1)).await;
    Ok(overview)
}

/// Pages `inspect` may open. A fixed list, so it can never open the
/// new-documentation form or start an assessment conversation.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum InspectPage {
    Dashboard,
    Plan,
    Docs,
    Conversations,
    Training,
}

pub async fn inspect(target: InspectPage) -> Result<PageSnapshot> {
    let page = open_page(match target {
        InspectPage::Dashboard => FAGBREV_URL,
        InspectPage::Plan => PLAN_URL,
        InspectPage::Docs => DOCUMENTATION_URL,
        InspectPage::Conversations => CONVERSATIONS_URL,
        InspectPage::Training => TRAINING_DAYS_URL,
    })
    .await?;
    wait_for_stable(
        &page,
        "page text",
        PAGE_WAIT,
        session::SNAPSHOT_JS,
        |snapshot: &PageSnapshot| (snapshot.text.len() > 40).then_some(Duration::from_millis(1500)),
    )
    .await
}

/// Lists that are `null` until their page is there, and empty until it loads.
fn list_settle<T>(list: &Option<Vec<T>>) -> Option<Duration> {
    let list = list.as_ref()?;
    Some(if list.is_empty() {
        EMPTY_SETTLE
    } else {
        SETTLE
    })
}

pub async fn list_conversations() -> Result<Vec<Conversation>> {
    let page = open_page(CONVERSATIONS_URL).await?;
    wait_for_stable(
        &page,
        "the assessment conversations",
        PAGE_WAIT,
        // Only reads: the links here start or prepare a conversation.
        r#"() => {
            const normalize = value => (value || '').replace(/\s+/g, ' ').trim();
            const main = document.querySelector('main');
            if (!main || normalize(main.querySelector('h1')?.innerText) !== 'Samtaler') return null;
            const cards = Array.from(main.querySelectorAll('section')).filter(card => card.querySelector('a[href^="/l/vurderingssamtaler/"]'));
            return cards.map(card => {
                const href = card.querySelector('a[href^="/l/vurderingssamtaler/"]').getAttribute('href');
                let group = card, heading = null;
                while (group && group !== main && !heading) {
                    group = group.parentElement;
                    heading = group?.querySelector('h2');
                }
                const smalls = Array.from(card.querySelectorAll('small'));
                const when = smalls.find(small => /\bkl\.\s*\d/.test(normalize(small.innerText)));
                return {
                    id: href.split('/')[3].split('?')[0],
                    title: normalize(card.querySelector('p')?.innerText) || null,
                    upcoming: normalize(heading?.innerText).startsWith('Kommende'),
                    when: normalize(when?.innerText) || null,
                    labels: smalls.filter(small => small !== when).map(small => normalize(small.innerText)).filter(Boolean)
                };
            });
        }"#,
        list_settle::<Conversation>,
    )
    .await
    .map(Option::unwrap_or_default)
}

pub async fn list_training_days() -> Result<Vec<TrainingDay>> {
    let page = open_page(TRAINING_DAYS_URL).await?;
    wait_for_stable(
        &page,
        "the training days",
        PAGE_WAIT,
        r#"() => {
            const normalize = value => (value || '').replace(/\s+/g, ' ').trim();
            const main = document.querySelector('main');
            if (!main || !normalize(main.innerText)) return null;
            return Array.from(main.querySelectorAll('table')).flatMap(table => {
                const columns = Array.from(table.querySelectorAll('th')).map(cell => normalize(cell.innerText).toLowerCase());
                const heading = normalize(table.closest('.vcard')?.parentElement?.querySelector('h3')?.innerText) || null;
                return Array.from(table.querySelectorAll('tbody tr')).map(row => {
                    const cell = name => normalize(row.querySelectorAll('td')[columns.indexOf(name)]?.innerText) || null;
                    return { title: cell('navn'), when: cell('tidspunkt'), status: cell('status'), section: heading };
                }).filter(day => day.title);
            });
        }"#,
        list_settle::<TrainingDay>,
    )
    .await
    .map(Option::unwrap_or_default)
}

fn documentation_status_from_ui(
    label: Option<&str>,
    icon: Option<&str>,
    color: Option<&str>,
) -> DocumentationStatus {
    let label = label.unwrap_or_default().trim().to_lowercase();
    let icon = icon.unwrap_or_default().trim().to_lowercase();
    let color = color.unwrap_or_default().trim().to_lowercase();

    if label == "sendt" {
        return DocumentationStatus::Submitted;
    }
    if label == "godkjent" || icon == "check-circle" || color == "bg-positive" {
        return DocumentationStatus::Approved;
    }
    if label == "må rettes"
        || label == "trenger endring"
        || (icon == "edit-2" && color == "bg-negative")
    {
        return DocumentationStatus::NeedsCorrection;
    }
    if label == "til vurdering" || icon == "clock" {
        return DocumentationStatus::InReview;
    }
    if label == "kladd" || (icon == "edit" && color == "bg-dark") {
        return DocumentationStatus::Draft;
    }
    if label == "avvist" {
        return DocumentationStatus::Rejected;
    }

    DocumentationStatus::Unknown
}

fn parse_feedback(document_id: &str, entries: Vec<FeedbackSnapshot>) -> Vec<FeedbackRecord> {
    entries
        .into_iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let text = entry.text.trim().to_string();
            (!text.is_empty()).then_some(FeedbackRecord {
                ordinal: index as u32 + 1,
                document_id: document_id.to_string(),
                status: Some(documentation_status_from_ui(
                    entry.status_label.as_deref(),
                    entry.status_icon.as_deref(),
                    entry.status_color.as_deref(),
                ))
                .filter(|status| *status != DocumentationStatus::Unknown),
                author: entry
                    .author
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty()),
                timestamp: entry
                    .timestamp
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty()),
                text,
                attachments: entry.attachments,
            })
        })
        .collect()
}

fn parse_half_year_tasks(entries: Vec<HalfYearTaskSnapshot>) -> Vec<HalfYearTask> {
    entries
        .into_iter()
        .map(|entry| {
            let status = documentation_status_from_ui(
                entry.status_label.as_deref(),
                entry.status_icon.as_deref(),
                entry.status_color.as_deref(),
            );
            HalfYearTask {
                ordinal: entry.ordinal,
                title: entry.title,
                task_text: entry
                    .task_text
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty()),
                status: (status != DocumentationStatus::Unknown).then_some(status),
                documentation_count: entry.documentation_count,
                linked_documentation: entry.linked_documentation,
            }
        })
        .collect()
}

fn parse_documentation_rows(rows: Vec<DocumentationRowSnapshot>) -> Vec<DocumentationRecord> {
    rows.into_iter()
        .map(|row| DocumentationRecord {
            id: row.id,
            url: row.url,
            title: row.title,
            updated_at: row.updated_at,
            status: documentation_status_from_ui(
                None,
                row.status_icon.as_deref(),
                row.status_color.as_deref(),
            ),
            ..DocumentationRecord::default()
        })
        .collect()
}

fn parse_target_summary(text: Option<&str>) -> Option<DocumentationTargetSummary> {
    let text = text?.trim();
    if text.is_empty() {
        return None;
    }

    let mut summary = DocumentationTargetSummary {
        summary_text: Some(text.to_string()),
        ..DocumentationTargetSummary::default()
    };
    let mut current_goal = None;
    let mut saw_target_data = false;

    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if line.eq_ignore_ascii_case("LÆREPLAN") {
            continue;
        }
        if summary.learning_plan.is_none() && line.starts_with("Læreplan") {
            summary.learning_plan = Some(line.to_string());
            continue;
        }
        if line.contains("Kompetansemål") {
            summary.category = Some(line.to_string());
            continue;
        }
        if line.contains("mål og") && line.contains("delmål") {
            continue;
        }
        if line.eq_ignore_ascii_case("Ingen kompetansemål tilknyttet") {
            continue;
        }
        if let Some((number, title)) = numbered_heading(line)
            && (1..=21).contains(&number)
        {
            summary.competency_goals.push(CompetencyGoalReference {
                number,
                title: Some(title.to_string()),
                id: None,
            });
            current_goal = Some(number);
            saw_target_data = true;
            continue;
        }
        if line.ends_with("dok.") || line.starts_with("Halvårsoppgaver") {
            continue;
        }
        if let Some(goal_number) = current_goal {
            summary.delmal.push(Delmal {
                goal_number,
                number: None,
                title: line.to_string(),
                id: None,
                status: None,
                status_count: None,
            });
            saw_target_data = true;
        }
    }

    (saw_target_data || summary.learning_plan.is_some() || summary.category.is_some())
        .then_some(summary)
}

fn documentation_record_from_detail(
    id: String,
    url: String,
    snapshot: DocumentationDetailSnapshot,
) -> DocumentationRecord {
    DocumentationRecord {
        id: Some(id.clone()),
        url: Some(url),
        title: snapshot.title,
        content: snapshot
            .content_text
            .filter(|value| !value.trim().is_empty()),
        content_html: snapshot
            .content_html
            .filter(|value| !value.trim().is_empty()),
        // Detail-page icons can belong to feedback or other unrelated controls.
        // Only an explicit status label is safe evidence for the document itself.
        status: documentation_status_from_ui(snapshot.status_label.as_deref(), None, None),
        updated_at: snapshot.updated_at,
        attachments: snapshot.attachments,
        target_summary: parse_target_summary(snapshot.target_text.as_deref()),
        feedback: parse_feedback(&id, snapshot.feedback),
        ..DocumentationRecord::default()
    }
}

async fn plan_page() -> Result<Page> {
    let page = open_page(PLAN_URL).await?;
    wait_for_text(&page, "KOMPETANSEMÅL").await?;
    Ok(page)
}

async fn half_year_page() -> Result<Page> {
    let page = plan_page().await?;
    let _: bool = wait_for(
        &page,
        "the half-year assignments tab",
        PAGE_WAIT,
        r#"() => { const tab = Array.from(document.querySelectorAll('[role="tab"], button')).find(element => (element.textContent || '').replace(/\s+/g, ' ').toLowerCase().includes('halvårsoppgaver')); if (!tab) return false; if (tab.getAttribute('aria-selected') !== 'true') tab.click(); return true; }"#,
        |found| *found,
    )
    .await?;
    wait_for_text(&page, "Minifagprøve").await?;
    Ok(page)
}

async fn half_year_tasks_snapshot(page: &Page) -> Result<Vec<HalfYearTaskSnapshot>> {
    let titles = serde_json::to_string(&HALF_YEAR_TASK_TITLES)?;
    page.evaluate(format!(
        r#"() => {{
            const titles = {titles};
            const normalize = value => (value || '').replace(/\s+/g, ' ').trim();
            const buttons = Array.from(document.querySelectorAll('main button.FExpantion-trigger'));
            titles.forEach(expected => {{
                const button = buttons.find(candidate => {{
                    const heading = candidate.querySelector('.FExpantion-header');
                    const title = normalize((heading?.innerText || candidate.innerText).replace(/^\s*\d+\s*/, ''));
                    return title === expected;
                }});
                if (button && !button.parentElement?.querySelector('.FExpantion-arrow-open')) button.click();
            }});
            return true;
        }}"#
    ))
    .await?
    .into_value::<bool>()?;
    let script = format!(
        r#"() => {{
            const titles = {titles};
            const normalize = value => (value || '').replace(/\s+/g, ' ').trim();
            const buttons = Array.from(document.querySelectorAll('main button.FExpantion-trigger'));
            return titles.map((expected, index) => {{
                const button = buttons.find(candidate => {{
                    const heading = candidate.querySelector('.FExpantion-header');
                    const title = normalize((heading?.innerText || candidate.innerText).replace(/^\s*\d+\s*/, ''));
                    return title === expected;
                }});
                if (!button) return null;
                const root = button.parentElement;
                const heading = button.querySelector('.FExpantion-header');
                const title = normalize((heading?.innerText || button.innerText).replace(/^\s*\d+\s*/, ''));
                const statusIcon = root?.querySelector('.FExpantion-header i[data-name], .FExpantion-header i[data-type]');
                const documentationButton = Array.from(root?.querySelectorAll('button') || [])
                    .find(candidate => normalize(candidate.innerText).startsWith('Se tilknyttede dokumentasjoner'));
                const documentationMatch = documentationButton?.innerText.match(/\((\d+)\)/);
                const editor = root?.querySelector('.FExpantion-content .ql-editor');
                const linked = Array.from(root?.querySelectorAll('a[href^="/l/dokumentasjon/"]') || [])
                    .map(anchor => {{
                        const href = anchor.getAttribute('href');
                        const match = href?.match(/^\/l\/dokumentasjon\/([^/?#]+)$/);
                        return {{ id: match ? match[1] : null, title: normalize(anchor.innerText) || null, status: null }};
                    }});
                return {{
                    ordinal: index + 1,
                    title,
                    task_text: editor?.innerText?.replace(/\n\s*\n+/g, '\n').trim() || null,
                    status_label: null,
                    status_icon: statusIcon?.getAttribute('data-name') || statusIcon?.getAttribute('data-type') || null,
                    status_color: null,
                    documentation_count: documentationMatch ? Number(documentationMatch[1]) : null,
                    linked_documentation: linked
                }};
            }}).filter(Boolean);
        }}"#
    );
    wait_for_stable(
        page,
        "the half-year assignments",
        PAGE_WAIT,
        &script,
        |tasks: &Vec<HalfYearTaskSnapshot>| {
            if tasks.len() < HALF_YEAR_TASK_TITLES.len() {
                return None;
            }
            let loaded = tasks.iter().all(|task| task.task_text.is_some());
            Some(if loaded { SETTLE } else { EMPTY_SETTLE })
        },
    )
    .await
}

fn parse_goals_from_page_text(text: &str) -> Vec<CompetencyGoal> {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    let headings = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            let (number, title) = numbered_heading(line)?;
            (1..=21).contains(&number).then_some((index, number, title))
        })
        .collect::<Vec<_>>();
    let count_before = headings
        .iter()
        .filter(|(index, _, _)| {
            index
                .checked_sub(1)
                .and_then(|previous| lines[previous].parse::<u32>().ok())
                .is_some()
        })
        .count();
    let count_after = headings
        .iter()
        .filter(|(index, _, _)| {
            lines
                .get(index + 1)
                .and_then(|line| line.parse::<u32>().ok())
                .is_some()
        })
        .count();
    let count_after_heading = count_after > count_before;
    let mut goals = Vec::new();

    for (index, number, title) in headings {
        // The plan has rendered the count both before and after the heading
        // in different UI states. Looking only for a preceding count made
        // the authenticated list silently become [].
        let status_count = if count_after_heading {
            lines
                .get(index + 1)
                .and_then(|line| line.parse::<u32>().ok())
        } else {
            index
                .checked_sub(1)
                .and_then(|previous| lines[previous].parse::<u32>().ok())
        };
        let Some(status_count) = status_count else {
            continue;
        };

        if goals
            .iter()
            .any(|goal: &CompetencyGoal| goal.number == number)
        {
            continue;
        }
        goals.push(CompetencyGoal {
            number,
            title: title.to_string(),
            status_count,
            id: None,
            status: None,
        });
    }

    goals
}

fn goal_list_is_complete(goals: &[CompetencyGoal]) -> bool {
    goals.len() == 21 && (1..=21).all(|number| goals.iter().any(|goal| goal.number == number))
}

fn goal_list_error(goals: &[CompetencyGoal], snapshot: &PageSnapshot) -> anyhow::Error {
    anyhow::anyhow!(
        "could not parse the 21 competency goals from the authenticated læreplan page: found {} numbered goals (page title: {:?}, url: {:?}); the Fagbrev UI may still be loading or its goal layout may have changed",
        goals.len(),
        snapshot.title,
        snapshot.url
    )
}

/// The smallest page-size option exposed by the documentation table that can
/// satisfy a bounded read. The caller still trims the returned rows to its
/// requested limit.
pub(crate) fn documentation_page_size_for_limit(limit: u32) -> u32 {
    DOCUMENTATION_PAGE_SIZES
        .into_iter()
        .find(|page_size| *page_size >= limit)
        .unwrap_or(200)
}

fn numbered_heading(line: &str) -> Option<(u8, &str)> {
    let (number, title) = line.split_once(". ")?;
    let number = number.parse::<u8>().ok()?;
    let title = title.trim();
    (!title.is_empty()).then_some((number, title))
}

fn push_expanded_delmal(goal_number: u8, delmal: &mut Vec<Delmal>, current: &mut Option<String>) {
    if let Some(title) = current.take()
        && !title.ends_with(':')
    {
        delmal.push(Delmal {
            goal_number,
            number: Some(delmal.len() as u16 + 1),
            title,
            id: None,
            status: None,
            status_count: None,
        });
    }
}

fn parse_expanded_goal_from_page_text(
    text: &str,
    goal_number: u8,
) -> (Option<String>, Option<u32>, Vec<Delmal>) {
    let mut title = None;
    let mut status_count = None;
    let mut in_goal = false;
    let mut delmal = Vec::new();
    let mut current_title: Option<String> = None;
    let mut pending_status_count = None;
    let mut in_delmal_list = false;
    let mut pending_delmal_count = None;

    for raw_line in text.lines().filter(|line| !line.trim().is_empty()) {
        let line = raw_line.trim();
        if let Some((number, heading)) = numbered_heading(line) {
            if number == goal_number {
                in_goal = true;
                title = Some(heading.to_string());
                status_count = pending_status_count.take();
                current_title = None;
                continue;
            }
            if in_goal && (1..=21).contains(&number) {
                break;
            }
        }

        if !in_goal {
            if let Ok(value) = line.parse::<u32>() {
                pending_status_count = Some(value);
            }
            continue;
        }

        if line.starts_with("Se tilknyttede dokumentasjoner")
            || line == "Ny dokumentasjon"
            || line.starts_with("Godkjent ")
            || line.starts_with("Til vurdering")
            || line.starts_with("Trenger endring")
            || line.starts_with("Last ned ")
        {
            break;
        }

        // The rendered "Delmål ( N )" list is authoritative. Bullets above it
        // belong to the goal description ("Forslag til oppgaver"), so drop them.
        if is_delmal_list_heading(line) {
            in_delmal_list = true;
            delmal.clear();
            current_title = None;
            continue;
        }
        if in_delmal_list {
            if let Ok(count) = line.parse::<u32>() {
                pending_delmal_count = Some(count);
            } else {
                delmal.push(Delmal {
                    goal_number,
                    number: Some(delmal.len() as u16 + 1),
                    title: line.to_string(),
                    id: None,
                    status: None,
                    status_count: pending_delmal_count.take(),
                });
            }
            continue;
        }

        if current_title.is_none() && line.parse::<u32>().is_ok() {
            status_count = line.parse::<u32>().ok();
            continue;
        }

        if let Some(activity) = line.strip_prefix("* ") {
            push_expanded_delmal(goal_number, &mut delmal, &mut current_title);
            let activity = activity.trim();
            if !activity.ends_with(':') {
                current_title = Some(activity.to_string());
            }
            continue;
        }

        if raw_line.chars().next().is_some_and(char::is_whitespace) {
            if let Some(current) = current_title.as_mut() {
                current.push(' ');
                current.push_str(line);
            }
        } else {
            // Unbulleted, non-indented text is a section heading or prose,
            // not another part of the preceding work activity.
            push_expanded_delmal(goal_number, &mut delmal, &mut current_title);
        }
    }

    push_expanded_delmal(goal_number, &mut delmal, &mut current_title);

    (title, status_count, delmal)
}

fn is_delmal_list_heading(line: &str) -> bool {
    line.strip_prefix("Delmål")
        .map(str::trim)
        .and_then(|rest| rest.strip_prefix('('))
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|count| count.trim().parse::<u32>().is_ok())
}

async fn competency_goal_attachment_snapshot(
    page: &Page,
    goal_number: u8,
    delmal_title: Option<&str>,
) -> Result<Vec<AttachmentMetadata>> {
    let delmal_title = serde_json::to_string(&delmal_title)?;
    page.evaluate(format!(
        r#"() => {{
            const normalize = value => (value || '').replace(/\s+/g, ' ').trim();
            const button = Array.from(document.querySelectorAll('main button')).find(element => new RegExp('(?:^|\\s){}\\.\\s').test(normalize(element.innerText)));
            const root = button?.parentElement;
            const target = {delmal_title};
            const all = Array.from(root?.querySelectorAll('.FFileViewerBtn') || []);
            const selected = target ? all.filter(element => {{
                let node = element.parentElement;
                while (node && node !== root) {{
                    if (normalize(node.innerText).includes(target)) return true;
                    node = node.parentElement;
                }}
                return false;
            }}) : all;
            return selected.map((element, index) => {{
                const clickable = element.matches('a,button') ? element : element.querySelector('a,button') || element.closest('a,button');
                const rawUrl = clickable?.getAttribute('href') || clickable?.getAttribute('data-url') || element.getAttribute('data-url');
                let url = null;
                try {{ const parsed = rawUrl ? new URL(rawUrl, window.location.href) : null; url = parsed && (parsed.protocol === 'http:' || parsed.protocol === 'https:') ? parsed.href : null; }} catch (_) {{}}
                const name = (element.querySelector('.FFileViewerBtn-content span')?.innerText || clickable?.getAttribute('aria-label') || element.getAttribute('title') || element.innerText || '').trim() || null;
                const mime = clickable?.getAttribute('data-mime-type') || clickable?.getAttribute('data-mime') || element.getAttribute('data-mime-type') || null;
                const sizeValue = clickable?.getAttribute('data-size-bytes') || element.getAttribute('data-size-bytes');
                const parsedSize = sizeValue && /^\d+$/.test(sizeValue) ? Number(sizeValue) : null;
                return {{ordinal: index + 1, name, url, mime_type: mime, size_bytes: parsedSize}};
            }});
        }}"#,
        goal_number
    ))
    .await?
    .into_value()
    .map_err(Into::into)
}

/// Open the new-documentation form and wait until its target picker is usable.
///
/// Clicking "Skriv ny dokumentasjon" creates a blank draft and routes to its
/// editor. The returned draft ID lets callers report that draft instead of
/// silently leaving an untitled entry behind when a later step fails.
async fn documentation_picker_page() -> Result<(Page, Option<String>)> {
    let page = open_page(DOCUMENTATION_URL).await?;
    let opened = async {
        wait_for_text(&page, "Skriv ny dokumentasjon").await?;
        page.evaluate(
            "() => { const button = Array.from(document.querySelectorAll('button')).find(button => (button.textContent || '').includes('Skriv ny dokumentasjon')); if (!button) return false; button.click(); return true; }",
        )
        .await?
        .into_value::<bool>()
        .map_err(anyhow::Error::from)
    }
    .await;
    match opened {
        Ok(true) => {}
        Ok(false) => {
            bail!("could not open the new documentation form");
        }
        Err(error) => {
            return Err(with_blank_draft_hint(error, None));
        }
    }

    let mut draft_id = None;
    for _ in 0..40 {
        let url = match page.url().await {
            Ok(url) => url.unwrap_or_default(),
            Err(error) => {
                return Err(with_blank_draft_hint(error.into(), None));
            }
        };
        if url.trim_end_matches('/').ends_with("/rediger") {
            draft_id = documentation_id_from_url(&url);
            break;
        }
        sleep(Duration::from_millis(250)).await;
    }

    let ready = async {
        wait_for_edit_form(&page).await?;
        wait_for_target_picker(&page).await
    }
    .await;
    if let Err(error) = ready {
        return Err(with_blank_draft_hint(error, draft_id.as_deref()));
    }
    Ok((page, draft_id))
}

fn with_blank_draft_hint(error: anyhow::Error, draft_id: Option<&str>) -> anyhow::Error {
    match draft_id {
        Some(id) => error.context(format!(
            "document {id} ({DOCUMENTATION_URL}/{id}) was created or may have been saved, but the operation is unconfirmed; inspect this ID and use `fagbrev write update` if needed, rather than creating another document"
        )),
        None => error.context(
            "opening the form may have created a blank \"Ingen tittel\" draft; check `fagbrev docs` before submitting again",
        ),
    }
}

/// Wait until every numbered competency goal is rendered as a picker label,
/// then reveal the delmål hidden behind "Vis N til" buttons.
async fn wait_for_target_picker(page: &Page) -> Result<()> {
    let mut goal_labels = 0;
    for _ in 0..40 {
        goal_labels = page
            .evaluate(
                "() => Array.from(document.querySelectorAll('main label')).filter(label => label.querySelector('.FCheckbox') && /^\\d+\\.\\s/.test((label.innerText || '').trim())).length",
            )
            .await?
            .into_value::<u32>()?;
        if goal_labels >= 21 {
            break;
        }
        sleep(Duration::from_millis(250)).await;
    }
    if goal_labels < 21 {
        bail!("the documentation target picker showed {goal_labels} of 21 competency goals");
    }

    for _ in 0..12 {
        let expanded: bool = page
            .evaluate(
                "() => { const buttons = Array.from(document.querySelectorAll('main button')).filter(button => /^Vis \\d+ til$/.test((button.innerText || '').replace(/\\s+/g, ' ').trim())); buttons.forEach(button => button.click()); return buttons.length > 0; }",
            )
            .await?
            .into_value()?;
        if !expanded {
            return Ok(());
        }
        sleep(Duration::from_millis(150)).await;
    }
    bail!("the documentation target picker kept showing \"Vis N til\" buttons")
}

async fn click_documentation_expansion(page: &Page, prefix: &str) -> Result<bool> {
    let prefix = serde_json::to_string(prefix)?;
    page.evaluate(format!(
        "() => {{ const button = Array.from(document.querySelectorAll('button')).find(button => (button.textContent || '').trim().startsWith({prefix})); if (!button) return false; button.click(); return true; }}"
    ))
    .await?
    .into_value()
    .map_err(Into::into)
}

async fn documentation_list_snapshot(page: &Page) -> Result<DocumentationListSnapshot> {
    page.evaluate(
        r#"() => {
            const rows = Array.from(document.querySelectorAll('table tr'))
                .filter(row => row.querySelectorAll('td').length >= 4)
                .map(row => {
                    const cells = row.querySelectorAll('td');
                    const href = row.querySelector('a[href^="/l/dokumentasjon/"]')?.getAttribute('href') || null;
                    const match = href && href.match(/^\/l\/dokumentasjon\/([^/?#]+)$/);
                    const icon = cells[0]?.querySelector('i[data-name], i[data-type]');
                    const statusContainer = cells[0]?.querySelector('[class*="bg-"]');
                    return {
                        id: match ? match[1] : null,
                        url: href ? new URL(href, window.location.href).href : null,
                        title: cells[1]?.innerText.trim() || null,
                        updated_at: cells[2]?.innerText.trim() || null,
                        status_icon: icon?.getAttribute('data-name') || icon?.getAttribute('data-type') || null,
                status_color: statusContainer?.className.match(/(?:^|\s)(bg-[^\s]+)/)?.[1] || null
                    };
                });
            const total_match = document.body.innerText.match(/\bav\s+(\d+)\b/i);
            const page_size = document.querySelector('input[role="combobox"]')?.value;
            return {
                page_size: page_size ? Number(page_size) : null,
                total: total_match ? Number(total_match[1]) : null,
                rows
            };
        }"#,
    )
    .await?
    .into_value()
    .map_err(Into::into)
}

/// Whether the table shows rows, or `Some(true)` when it says it has none.
fn documentation_table_is_empty(readiness: &DocumentationTableReadiness) -> Option<bool> {
    if !readiness.has_table {
        return None;
    }
    if readiness.linked_rows > 0 {
        return Some(false);
    }
    let lower = readiness.body_text.to_lowercase();
    ["ingen data", "ingen dokumentasjoner", "ingen treff"]
        .iter()
        .any(|marker| lower.contains(marker))
        .then_some(true)
}

async fn wait_for_documentation_rows(page: &Page) -> Result<()> {
    let mut empty_since = None;
    let _: DocumentationTableReadiness = wait_for(
        page,
        "the documentation table",
        PAGE_WAIT,
        "() => ({ has_table: !!document.querySelector('table'), linked_rows: document.querySelectorAll('table a[href^=\"/l/dokumentasjon/\"]').length, body_text: document.body?.innerText || '' })",
        |readiness| match documentation_table_is_empty(readiness) {
            Some(false) => true,
            // The table says it is empty while it is still loading too.
            Some(true) => {
                empty_since.get_or_insert_with(Instant::now).elapsed() >= EMPTY_SETTLE
            }
            None => false,
        },
    )
    .await?;
    Ok(())
}

async fn documentation_detail_snapshot(page: &Page) -> Result<DocumentationDetailSnapshot> {
    page.evaluate(
        r#"() => {
            const main = document.querySelector('main');
            const knownStatuses = ['Kladd', 'Godkjent', 'Må rettes', 'Trenger endring', 'Til vurdering', 'Sendt', 'Avvist'];
            // The top status card is distinct from documentation text and feedback.
            // If its structure changes, return unknown instead of guessing.
            const statusCards = Array.from(main?.querySelectorAll('.vcard.bg-dark') || [])
                .filter(card => !card.closest('.ql-editor') && card.querySelector('i[data-name], i[data-type]'));
            const statusParagraphs = statusCards.flatMap(card => Array.from(card.querySelectorAll('p.text-lg.font-medium')))
                .filter(element => knownStatuses.includes(element.innerText.trim()));
            const statusParagraph = statusParagraphs.length === 1 ? statusParagraphs[0] : null;
            const statusIcon = Array.from(main?.querySelectorAll('i[data-name], i[data-type]') || [])
                .find(element => ['check-circle', 'edit', 'edit-2', 'clock'].includes(element.getAttribute('data-name') || element.getAttribute('data-type')));
            const colorContainer = statusIcon?.closest('[class*="bg-"]');
            const updated = Array.from(main?.querySelectorAll('small') || [])
                .find(element => element.innerText.trim().startsWith('Sist endret:'));
            const editors = Array.from(main?.querySelectorAll('.ql-editor') || []);
            const content = editors.find(element => !element.classList.contains('fb-editor')) || editors[0];
            const attachmentButton = Array.from(main?.querySelectorAll('button') || [])
                .find(button => /^Vedlegg \(\d+\)$/.test(button.innerText.trim()));
            const attachmentPanel = attachmentButton?.closest('.FExpantion');
            const attachmentMetadata = root => Array.from(root?.querySelectorAll('.FFileViewerBtn') || [])
                .map((element, index) => {
                    const clickable = element.matches('a,button') ? element : element.querySelector('a,button') || element.closest('a,button');
                    const rawUrl = clickable?.getAttribute('href') || clickable?.getAttribute('data-url') || element.getAttribute('data-url');
                    let url = null;
                    try {
                        const parsed = rawUrl ? new URL(rawUrl, window.location.href) : null;
                        url = parsed && (parsed.protocol === 'http:' || parsed.protocol === 'https:') ? parsed.href : null;
                    } catch (_) {}
                    const name = (element.querySelector('.FFileViewerBtn-content span')?.innerText || clickable?.getAttribute('aria-label') || element.getAttribute('title') || element.innerText || '').trim() || null;
                    const mime = clickable?.getAttribute('data-mime-type') || clickable?.getAttribute('data-mime') || element.getAttribute('data-mime-type') || null;
                    const sizeValue = clickable?.getAttribute('data-size-bytes') || element.getAttribute('data-size-bytes');
                    const parsedSize = sizeValue && /^\d+$/.test(sizeValue) ? Number(sizeValue) : null;
                    return {ordinal: index + 1, name, url, mime_type: mime, size_bytes: parsedSize};
                });
            const attachments = attachmentMetadata(attachmentPanel);
            const targetButton = Array.from(main?.querySelectorAll('button') || [])
                .find(button => button.innerText.trim().startsWith('Se kompetansemål'));
            const targetPanel = targetButton?.closest('.FExpantion');
            const feedbackCard = Array.from(main?.querySelectorAll('.vcard') || [])
                .find(card => Array.from(card.querySelectorAll('h3')).some(heading => heading.innerText.trim() === 'Tilbakemeldinger'));
            const feedback = Array.from(feedbackCard?.querySelectorAll('.divide-y > div') || [])
                .map(item => {
                    const badge = item.querySelector('.FBadge');
                    const icon = badge?.querySelector('i[data-name], i[data-type]');
                    return {
                        status_label: badge?.innerText.trim() || null,
                        status_icon: icon?.getAttribute('data-name') || icon?.getAttribute('data-type') || null,
                        status_color: null,
                        author: item.querySelector('span')?.innerText.trim() || null,
                        timestamp: item.querySelector('small')?.innerText.trim() || null,
                        text: item.querySelector('p')?.innerText.trim() || '',
                        attachments: attachmentMetadata(item)
                    };
                })
            return {
                title: main?.querySelector('h3')?.innerText.trim() || null,
                status_label: statusParagraph?.innerText.trim() || null,
                status_icon: statusIcon?.getAttribute('data-name') || statusIcon?.getAttribute('data-type') || null,
                status_color: colorContainer?.className.match(/(?:^|\s)(bg-[^\s]+)/)?.[1] || null,
                updated_at: updated?.innerText.replace(/^Sist endret:\s*/, '').trim() || null,
                content_text: content?.innerText.trim() || null,
                content_html: content?.innerHTML || null,
                attachments,
                target_text: targetPanel?.innerText.trim() || null,
                feedback
            };
        }"#,
    )
    .await?
    .into_value()
    .map_err(Into::into)
}

async fn wait_for_feedback_section(page: &Page) -> Result<()> {
    for _ in 0..20 {
        let rendered: bool = page
            .evaluate(
                "() => { const card = Array.from(document.querySelectorAll('main .vcard')).find(element => Array.from(element.querySelectorAll('h3')).some(heading => heading.innerText.trim() === 'Tilbakemeldinger')); if (!card) return false; return !!card.querySelector('.divide-y > div') || (card.innerText || '').includes('Ingen tilbakemeldinger'); }",
            )
            .await?
            .into_value()?;
        if rendered {
            return Ok(());
        }
        sleep(Duration::from_millis(250)).await;
    }
    Ok(())
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// The value the table's own `?status=` filter uses.
fn status_filter(status: DocumentationStatus) -> Result<&'static str> {
    Ok(match status {
        DocumentationStatus::Draft => "Kladd",
        DocumentationStatus::NeedsCorrection => "Må rettes",
        DocumentationStatus::Approved => "Godkjent",
        DocumentationStatus::Submitted | DocumentationStatus::InReview => "Sendt",
        DocumentationStatus::Rejected => "Avvist",
        DocumentationStatus::Unknown => bail!("cannot filter on an unknown status"),
    })
}

fn documentation_list_url(
    page_number: u32,
    page_size: u32,
    query: Option<&str>,
    status: Option<&str>,
) -> String {
    let query = percent_encode(query.map(str::trim).unwrap_or_default());
    let mut url = format!("{DOCUMENTATION_URL}?size={page_size}&p={page_number}&q={query}");
    if let Some(status) = status {
        url.push_str(&format!("&status={}", percent_encode(status)));
    }
    url
}

pub async fn list_documentation(
    page_number: u32,
    page_size: u32,
    query: Option<String>,
    status: Option<DocumentationStatus>,
) -> Result<DocumentationPage> {
    if page_number == 0 {
        bail!("page must be at least 1");
    }
    if !DOCUMENTATION_PAGE_SIZES.contains(&page_size) {
        bail!("page size must be one of 6, 12, 18, 24, 100, or 200");
    }

    // The table keeps its last search/page size/page in localStorage. Always
    // pass all three in the URL so a previous query cannot leak into this read.
    let filter = status.map(status_filter).transpose()?;
    let url = documentation_list_url(page_number, page_size, query.as_deref(), filter);
    let page = open_page(&url).await?;
    wait_for_documentation_rows(&page).await?;

    let snapshot = documentation_list_snapshot(&page).await?;
    let mut items = parse_documentation_rows(snapshot.rows);
    if let Some(status) = status {
        for item in &mut items {
            if item.status == DocumentationStatus::Unknown {
                item.status = status;
            } else if status_filter(item.status).ok() != filter {
                bail!("the documentation table ignored the status filter");
            }
        }
    }
    Ok(DocumentationPage {
        page: page_number,
        page_size: snapshot.page_size.unwrap_or(page_size),
        total: snapshot.total.or(items.is_empty().then_some(0)),
        items,
    })
}

pub async fn get_documentation(document_id: &str) -> Result<DocumentationRecord> {
    validate_documentation_id(document_id)?;

    let url = format!("{DOCUMENTATION_URL}/{document_id}");
    let page = open_page(&url).await?;
    wait_for_text(&page, "Sist endret:").await?;
    wait_for_feedback_section(&page).await?;
    let _ = click_documentation_expansion(&page, "Vedlegg (").await?;
    let _ = click_documentation_expansion(&page, "Se kompetansemål").await?;
    sleep(Duration::from_millis(250)).await;
    let actual_url = page.url().await?.unwrap_or_default();
    if actual_url.trim_end_matches('/') != url {
        bail!(
            "requested document {document_id}, but the visible page has a different URL: {actual_url}"
        );
    }
    let snapshot = documentation_detail_snapshot(&page).await?;
    let result = documentation_record_from_detail(document_id.to_string(), actual_url, snapshot);
    Ok(result)
}

pub fn validate_documentation_id(document_id: &str) -> Result<()> {
    if document_id.is_empty()
        || !document_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        bail!("document_id must be the ID from a Fagbrev documentation link");
    }
    Ok(())
}

/// Validate a target before a write is allowed to reach the browser UI.
///
/// Delmål are UI-local references in the current site, so a write requires
/// both the parent goal number and the visible ordinal/title. No backend ID is
/// inferred here.
pub fn validate_documentation_target(target: &DocumentationTarget) -> Result<()> {
    if target.competency_goal.is_none() && target.delmal.is_none() {
        bail!("target must include a competency_goal, a delmal, or both");
    }

    if let Some(goal) = &target.competency_goal {
        if !(1..=21).contains(&goal.number) {
            bail!("competency_goal.number must be between 1 and 21");
        }
        if goal
            .title
            .as_deref()
            .is_some_and(|title| title.trim().is_empty())
        {
            bail!("competency_goal.title cannot be empty when provided");
        }
    }

    if let Some(delmal) = &target.delmal {
        if !(1..=21).contains(&delmal.goal_number) {
            bail!("delmal.goal_number must be between 1 and 21");
        }
        if delmal.number.is_none_or(|number| number == 0) {
            bail!("delmal.number is required and must be greater than zero");
        }
        if delmal.title.trim().is_empty() {
            bail!("delmal.title cannot be empty");
        }
        if target
            .competency_goal
            .as_ref()
            .is_some_and(|goal| goal.number != delmal.goal_number)
        {
            bail!("competency_goal.number must match delmal.goal_number");
        }
    }

    Ok(())
}

/// Compare the saved UI text conservatively while tolerating HTML whitespace.
fn comparable_document_text(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn verify_saved_documentation(
    record: &DocumentationRecord,
    document_id: &str,
    title: &str,
    content: &str,
    target: &DocumentationTarget,
) -> Result<()> {
    if record.id.as_deref() != Some(document_id)
        || record
            .url
            .as_deref()
            .and_then(documentation_id_from_url)
            .as_deref()
            != Some(document_id)
    {
        bail!("saved document identity could not be verified");
    }
    if record
        .title
        .as_deref()
        .map(comparable_document_text)
        .as_deref()
        != Some(comparable_document_text(title).as_str())
    {
        bail!("saved title differs from the expected title");
    }
    let expected_content = comparable_document_text(content);
    if expected_content.is_empty()
        || record
            .content
            .as_deref()
            .map(comparable_document_text)
            .as_deref()
            != Some(expected_content.as_str())
    {
        bail!("saved content is empty, unavailable, or differs from the expected content");
    }
    let summary = record
        .target_summary
        .as_ref()
        .context("saved target selection could not be read")?;
    if target.delmal.is_some() {
        // The detail page shows selected titles, not their ordinal in the full
        // plan. Do not claim that an ordinal has been verified by guessing.
        bail!(
            "saved delmål ordinal cannot be verified from the detail page; inspect this document manually"
        );
    }
    if let Some(goal) = &target.competency_goal {
        if summary.competency_goals.len() != 1
            || !summary.delmal.is_empty()
            || summary.competency_goals[0].number != goal.number
        {
            bail!("saved target selection differs from the expected competency goal");
        }
        if let Some(expected_title) = &goal.title
            && summary.competency_goals[0]
                .title
                .as_deref()
                .map(comparable_document_text)
                .as_deref()
                != Some(comparable_document_text(expected_title).as_str())
        {
            bail!("saved competency goal title differs from the expected title");
        }
    }
    if target.competency_goal.is_none() && target.delmal.is_none() {
        bail!("an expected target is required to verify the saved document");
    }
    Ok(())
}

fn documentation_id_from_url(url: &str) -> Option<String> {
    let id = url.split("/l/dokumentasjon/").nth(1)?.split('/').next()?;
    (!id.is_empty()
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_')))
    .then(|| id.to_string())
}

async fn fill_new_documentation_form(
    page: &Page,
    title: &str,
    content: &str,
    target: &DocumentationTarget,
) -> Result<()> {
    fill_documentation_form(page, title, content, Some(target), false).await
}

/// Fill the visible title/editor fields and, when requested, replace the
/// currently selected competency-goal/delmål checkboxes.
///
/// `replacement_target = None` deliberately leaves the existing selection
/// untouched. This is used by updates that only change title/content.
async fn fill_documentation_form(
    page: &Page,
    title: &str,
    content: &str,
    replacement_target: Option<&DocumentationTarget>,
    replace_targets: bool,
) -> Result<()> {
    let title = serde_json::to_string(title)?;
    let expected_title = title.clone();
    let mut targets = Vec::new();
    if let Some(target) = replacement_target {
        if let Some(goal) = &target.competency_goal {
            targets.push(serde_json::json!({
                "kind": "competency_goal",
                "number": goal.number,
                "title": goal.title,
            }));
        }
        if let Some(delmal) = &target.delmal {
            targets.push(serde_json::json!({
                "kind": "delmal",
                "goal_number": delmal.goal_number,
                "number": delmal.number,
                "title": delmal.title,
            }));
        }
    }
    let targets = serde_json::to_string(&targets)?;
    let replace_targets = serde_json::to_string(&replace_targets)?;

    let result: UiMutationResult = page
        .evaluate(format!(
            r#"() => {{
                const targets = {targets};
                const replaceTargets = {replace_targets};
                const normalize = value => (value || '').replace(/\s+/g, ' ').trim();
                const comparable = value => normalize(value).toLocaleLowerCase('nb').replace(/[.:]+$/, '');
                const labels = Array.from(document.querySelectorAll('main label'));
                const found = targets.map(target => ({{ target, label: null }}));
                let currentGoal = null;
                let delmalOrdinal = 0;

                for (const label of labels) {{
                    const text = normalize(label.innerText);
                    const checkbox = label.querySelector('.FCheckbox');
                    const goalMatch = text.match(/^(\d+)\.\s+/);
                    if (checkbox && goalMatch) {{
                        currentGoal = Number(goalMatch[1]);
                        delmalOrdinal = 0;
                        const goalText = comparable(label.querySelector('.FCheckbox span')?.innerText || text);
                        for (const item of found.filter(item => item.target.kind === 'competency_goal')) {{
                            const titleMatches = !item.target.title || goalText.startsWith(comparable(`${{item.target.number}}. ${{item.target.title}}`));
                            if (currentGoal === item.target.number && titleMatches) item.label = label;
                        }}
                        continue;
                    }}
                    if (!checkbox || currentGoal === null) continue;
                    delmalOrdinal += 1;
                    for (const item of found.filter(item => item.target.kind === 'delmal')) {{
                        const titleMatches = !item.target.title || comparable(text) === comparable(item.target.title);
                        if (currentGoal === item.target.goal_number && delmalOrdinal === item.target.number && titleMatches) item.label = label;
                    }}
                }}

                const missing = found.filter(item => !item.label).map(item => item.target.kind);
                if (missing.length) {{
                    const goals = labels.filter(label => label.querySelector('.FCheckbox') && /^\d+\.\s/.test(normalize(label.innerText))).length;
                    return {{ok: false, missing, message: `one or more target references were not found in the visible picker (${{goals}} goal labels, ${{labels.length}} labels)`}};
                }}

                const input = document.querySelector('input[placeholder="Dokumentasjonavn"]');
                const editor = document.querySelector('main .ql-editor');
                if (!input || !editor) return {{ok: false, missing: [], message: 'the documentation title or editor field was not exposed by the UI'}};

                const selected = new Set(found.map(item => item.label.querySelector('.FCheckbox[role="checkbox"]')));
                if (selected.has(null)) return {{ok: false, missing: [], message: 'a target checkbox was not available'}};
                const controls = Array.from(document.querySelectorAll('main label .FCheckbox[role="checkbox"]'));
                for (const control of controls) {{
                    const checked = control.getAttribute('aria-checked');
                    if (checked !== 'true' && checked !== 'false') return {{ok: false, missing: [], message: 'target checkbox state is unknown'}};
                    const shouldSelect = selected.has(control);
                    if ((shouldSelect && checked === 'false') || (replaceTargets && !shouldSelect && checked === 'true')) control.click();
                }}
                return {{ok: true, missing: [], message: null}};
            }}"#
        ))
        .await?
        .into_value()?;

    if !result.ok {
        let mut detail = result
            .message
            .unwrap_or_else(|| "the documentation form could not be prepared".to_string());
        if !result.missing.is_empty() {
            detail.push_str(&format!(" (missing: {})", result.missing.join(", ")));
        }
        bail!(detail);
    }
    let title_ready: bool = page.evaluate("() => { const input = document.querySelector('input[placeholder=\"Dokumentasjonavn\"]'); if (!input) return false; input.focus(); input.select(); return true; }").await?.into_value()?;
    if !title_ready {
        bail!("title field unavailable; save was not attempted");
    }
    page.execute(InsertTextParams::new(serde_json::from_str::<String>(
        &expected_title,
    )?))
    .await?;
    let editor_ready: bool = page.evaluate("() => { const editor = document.querySelector('main .ql-editor'); if (!editor) return false; editor.focus(); const range = document.createRange(); range.selectNodeContents(editor); const selection = window.getSelection(); selection.removeAllRanges(); selection.addRange(range); return true; }").await?.into_value()?;
    if !editor_ready {
        bail!("editor unavailable; save was not attempted");
    }
    page.execute(InsertTextParams::new(content.to_string()))
        .await?;
    let expected_content = serde_json::to_string(&comparable_document_text(content))?;
    let filled: bool = page.evaluate(format!(r#"() => {{ const normalize = s => (s || '').replace(/\s+/g, ' ').trim(); return document.querySelector('input[placeholder="Dokumentasjonavn"]')?.value === {expected_title} && normalize(document.querySelector('main .ql-editor')?.innerText) === {expected_content}; }}"#)).await?.into_value()?;
    if !filled {
        bail!("filled title or content did not match; save was not attempted");
    }
    if let Some(target) = replacement_target {
        let expected = target.competency_goal.as_ref().map(|goal| goal.number);
        let script = format!(
            r#"() => {{
            const expected = {};
            const selected = Array.from(document.querySelectorAll('main label .FCheckbox[role="checkbox"][aria-checked="true"]'));
            return selected.length === 1 && selected[0].closest('label')?.innerText.trim().startsWith(`${{expected}}. `);
        }}"#,
            serde_json::to_string(&expected)?
        );
        let mut verified = false;
        for _ in 0..12 {
            if page.evaluate(script.clone()).await?.into_value::<bool>()? {
                verified = true;
                break;
            }
            sleep(Duration::from_millis(250)).await;
        }
        if !verified {
            bail!("target checkbox selection was not confirmed; save was not attempted");
        }
    }
    Ok(())
}

/// Create/save a documentation entry through the visible Fagbrev form.
///
/// This function is intentionally only called after
/// `confirm: true`. Opening this form itself may create a blank draft.
pub async fn submit_documentation(
    title: &str,
    content: &str,
    target: &DocumentationTarget,
    confirm: bool,
) -> Result<DocumentationRecord> {
    if !confirm {
        bail!("submit_documentation requires --confirm before opening the form");
    }
    validate_documentation_target(target)?;
    if target.delmal.is_some() {
        bail!("delmål selection cannot yet be verified safely; no document was created");
    }
    if title.trim().is_empty() {
        bail!("title cannot be empty");
    }
    if content.trim().is_empty() {
        bail!("content cannot be empty");
    }

    let (page, draft_id) = documentation_picker_page().await?;
    let result = async {
        let id = draft_id
            .as_deref()
            .context("draft ID was not visible; do not create another document")?;
        fill_new_documentation_form(&page, title, content, target).await?;
        click_save(&page).await?;
        let url = wait_for_saved_url(&page).await?;
        if url.trim_end_matches('/') != format!("{DOCUMENTATION_URL}/{id}") {
            bail!("save navigated to an unexpected document URL");
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let id = draft_id.as_deref();
    result.map_err(|error| with_blank_draft_hint(error, id))?;
    let id = id.context("draft ID is unknown; check the documentation list before trying again")?;
    let record = get_documentation(id)
        .await
        .map_err(|error| with_blank_draft_hint(error, Some(id)))?;
    verify_saved_documentation(&record, id, title, content, target)
        .map_err(|error| with_blank_draft_hint(error, Some(id)))?;
    Ok(record)
}

async fn click_save(page: &Page) -> Result<()> {
    let clicked: bool = page
        .evaluate(
            "() => { const button = Array.from(document.querySelectorAll('main button')).find(button => button.type === 'submit' && (button.textContent || '').trim() === 'Lagre'); if (!button) return false; button.click(); return true; }",
        )
        .await?
        .into_value()?;
    if !clicked {
        bail!("the documentation save control was not exposed by the UI");
    }
    Ok(())
}

/// Saving must route from `/{id}/rediger` back to the record.
async fn wait_for_saved_url(page: &Page) -> Result<String> {
    let mut url = String::new();
    for _ in 0..20 {
        sleep(Duration::from_millis(250)).await;
        url = page.url().await?.unwrap_or_default();
        if !url.trim_end_matches('/').ends_with("/rediger") {
            break;
        }
    }
    if url.is_empty() || url.trim_end_matches('/').ends_with("/rediger") {
        bail!("save was not confirmed: the editor did not navigate to the document");
    }
    Ok(url)
}

async fn wait_for_edit_form(page: &Page) -> Result<()> {
    for _ in 0..20 {
        let ready: bool = page
            .evaluate(
                "() => !!document.querySelector('input[placeholder=\"Dokumentasjonavn\"]') && !!document.querySelector('main .ql-editor') && Array.from(document.querySelectorAll('main button')).some(button => button.type === 'submit' && (button.textContent || '').trim() === 'Lagre')",
            )
            .await?
            .into_value()?;
        if ready {
            return Ok(());
        }
        sleep(Duration::from_millis(250)).await;
    }
    bail!("the documentation edit form did not finish loading")
}

/// Edit an existing documentation record through its visible editor.
///
/// The caller must provide the exact last-seen timestamp. The detail page is
/// read first after confirmation and the edit page is only opened if that
/// optimistic concurrency check still matches.
pub async fn update_documentation(
    document_id: &str,
    title: &str,
    content: &str,
    replacement_target: Option<&DocumentationTarget>,
    expected_updated_at: &str,
    confirm: bool,
) -> Result<DocumentationRecord> {
    validate_documentation_id(document_id)?;
    if !confirm {
        bail!("update_documentation requires --confirm before opening the edit form");
    }
    if title.trim().is_empty() {
        bail!("title cannot be empty");
    }
    if content.trim().is_empty() {
        bail!("content cannot be empty");
    }
    if expected_updated_at.trim().is_empty() {
        bail!("expected_updated_at is required for safe documentation updates");
    }
    if let Some(target) = replacement_target {
        validate_documentation_target(target)?;
        if target.delmal.is_some() {
            bail!(
                "document {document_id}: delmål selection cannot yet be verified safely; nothing was changed"
            );
        }
    }

    let current = get_documentation(document_id).await?;
    if replacement_target.is_none() {
        let summary = current
            .target_summary
            .as_ref()
            .context("existing target cannot be verified; nothing was changed")?;
        if summary.competency_goals.len() != 1 || !summary.delmal.is_empty() {
            bail!(
                "document {document_id}: existing target cannot be verified safely; nothing was changed"
            );
        }
    }
    let current_updated_at = current
        .updated_at
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("the documentation has no visible updated timestamp"))?;
    if current_updated_at != expected_updated_at {
        bail!(
            "documentation changed since it was read: expected updated_at {:?}, current value is {:?}",
            expected_updated_at,
            current_updated_at
        );
    }

    let url = format!("{DOCUMENTATION_URL}/{document_id}/rediger");
    let page = open_page(&url).await?;
    let result = async {
        wait_for_edit_form(&page).await?;
        if replacement_target.is_some() {
            wait_for_target_picker(&page).await?;
        }
        fill_documentation_form(
            &page,
            title,
            content,
            replacement_target,
            replacement_target.is_some(),
        )
        .await?;
        click_save(&page).await?;
        wait_for_saved_url(&page).await?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    result.with_context(|| {
        format!("document {document_id} may have been modified; inspect this ID before retrying")
    })?;

    let record = get_documentation(document_id).await.with_context(|| format!(
        "update of document {document_id} may have been applied, but could not be verified; inspect this ID before retrying"
    ))?;
    let expected_target = if let Some(target) = replacement_target {
        target.clone()
    } else {
        let summary = current.target_summary.as_ref().with_context(|| format!(
            "document {document_id}: previous target could not be read; update cannot be verified"
        ))?;
        DocumentationTarget {
            competency_goal: summary.competency_goals.first().cloned(),
            delmal: summary.delmal.first().cloned(),
        }
    };
    verify_saved_documentation(&record, document_id, title, content, &expected_target)
        .with_context(|| format!("update of document {document_id} may have been applied, but verification failed; inspect this ID before retrying"))?;
    if replacement_target.is_none() && current.target_summary != record.target_summary {
        bail!(
            "update of document {document_id} may have changed target selection; inspect this ID before retrying"
        );
    }
    Ok(record)
}

/// Attempt to delete a draft only when the visible detail page exposes a
/// clearly labelled delete control. Current Fagbrev pages do not expose one,
/// so the normal confirmed result is an explicit unsupported response.
pub async fn delete_documentation(
    document_id: &str,
    expected_status: DocumentationStatus,
    expected_updated_at: &str,
    confirm: bool,
) -> Result<DeleteDocumentationResult> {
    validate_documentation_id(document_id)?;
    if expected_status != DocumentationStatus::Draft {
        bail!("delete_documentation only permits expected_status=draft");
    }
    if expected_updated_at.trim().is_empty() {
        bail!("expected_updated_at is required for safe documentation deletion");
    }
    if !confirm {
        bail!("delete_documentation requires --confirm before opening a documentation page");
    }

    let current = get_documentation(document_id).await?;
    if current.status != DocumentationStatus::Draft {
        bail!("refusing to delete a documentation record that is not a draft");
    }
    let current_updated_at = current
        .updated_at
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("the documentation has no visible updated timestamp"))?;
    if current_updated_at != expected_updated_at {
        bail!(
            "documentation changed since it was read: expected updated_at {:?}, current value is {:?}",
            expected_updated_at,
            current_updated_at
        );
    }

    let url = format!("{DOCUMENTATION_URL}/{document_id}");
    let page = open_page(&url).await?;
    wait_for_text(&page, "Sist endret:").await?;

    async {
        let delete_visible: bool = page
            .evaluate(
                "() => Array.from(document.querySelectorAll('main button, main a')).some(element => /^(Slett|Slett dokumentasjon)$/.test((element.textContent || '').replace(/\\s+/g, ' ').trim()))",
            )
            .await?
            .into_value()?;
        if !delete_visible {
            return Ok(delete_unsupported_result(
                document_id,
                expected_status,
                expected_updated_at,
                current.status,
            ));
        }

        let clicked: bool = page
            .evaluate(
                "() => { const control = Array.from(document.querySelectorAll('main button, main a')).find(element => /^(Slett|Slett dokumentasjon)$/.test((element.textContent || '').replace(/\\s+/g, ' ').trim())); if (!control) return false; control.click(); return true; }",
            )
            .await?
            .into_value()?;
        if !clicked {
            bail!("the visible delete control could not be activated");
        }
        sleep(Duration::from_millis(750)).await;
        Ok(DeleteDocumentationResult {
            outcome: "unconfirmed".to_string(),
            confirmation_required: false,
            would_mutate: true,
            mutated: true,
            document_id: document_id.to_string(),
            expected_status,
            expected_updated_at: expected_updated_at.to_string(),
            status: Some(DocumentationStatus::Draft),
            message: "The delete button was clicked; whether the document is gone has not been checked. Look it up before retrying.".to_string(),
        })
    }
    .await
}

fn delete_unsupported_result(
    document_id: &str,
    expected_status: DocumentationStatus,
    expected_updated_at: &str,
    current_status: DocumentationStatus,
) -> DeleteDocumentationResult {
    DeleteDocumentationResult {
        outcome: "unsupported".to_string(),
        confirmation_required: false,
        would_mutate: false,
        mutated: false,
        document_id: document_id.to_string(),
        expected_status,
        expected_updated_at: expected_updated_at.to_string(),
        status: Some(current_status),
        message: "The current documentation page does not expose a clearly labelled delete action; nothing was changed.".to_string(),
    }
}

/// Request approval using the visible `Send inn` action on a documentation
/// detail page. If that action is absent, no click is attempted.
pub async fn request_approval(
    document_id: &str,
    title: &str,
    content: &str,
    target: &DocumentationTarget,
    confirm: bool,
) -> Result<RequestApprovalResult> {
    if !confirm {
        bail!("request_approval requires --confirm before opening a documentation page");
    }
    validate_documentation_id(document_id)?;
    validate_documentation_target(target)?;
    if target.delmal.is_some() {
        bail!(
            "document {document_id}: delmål selection cannot yet be verified safely; nothing was submitted"
        );
    }
    if title.trim().is_empty() || content.trim().is_empty() {
        bail!(
            "document {document_id}: expected title and content must not be empty; nothing was submitted"
        );
    }

    let url = format!("{DOCUMENTATION_URL}/{document_id}");
    let page = open_page(&url).await?;
    let result = async {
        let snapshot = wait_for_text(&page, "Sist endret:").await?;
        if snapshot.url.trim_end_matches('/') != url || !snapshot.text.contains("Sist endret:") {
            bail!("document {document_id}: detail page identity or loading could not be verified; nothing was submitted");
        }
        if !click_documentation_expansion(&page, "Se kompetansemål").await? {
            bail!("document {document_id}: target panel was not available; nothing was submitted");
        }
        sleep(Duration::from_millis(250)).await;
        let detail = documentation_detail_snapshot(&page).await?;
        let record = documentation_record_from_detail(document_id.to_string(), snapshot.url, detail);
        verify_saved_documentation(&record, document_id, title, content, target)
            .with_context(|| format!("document {document_id}: saved data could not be verified; nothing was submitted"))?;
        if !matches!(record.status, DocumentationStatus::Draft | DocumentationStatus::NeedsCorrection) {
            bail!("document {document_id}: current status is not a confirmed editable draft; nothing was submitted");
        }
        let clicked: bool = page
            .evaluate(
                "() => { const button = Array.from(document.querySelectorAll('main button')).find(button => (button.textContent || '').trim() === 'Send inn'); if (!button) return false; button.click(); return true; }",
            )
            .await
            .with_context(|| format!("document {document_id}: submission may have been activated; inspect this ID before retrying"))?
            .into_value()
            .with_context(|| format!("document {document_id}: submission may have been activated; inspect this ID before retrying"))?;
        if !clicked {
            return Ok(RequestApprovalResult {
                outcome: "unsupported".to_string(),
                confirmation_required: false,
                would_mutate: false,
                mutated: false,
                document_id: document_id.to_string(),
                url: Some(url.clone()),
                status: None,
                message: "The current documentation page does not expose a safe 'Send inn' approval action; nothing was changed.".to_string(),
            });
        }

        // Keep the page alive while the site's asynchronous submission starts.
        sleep(Duration::from_secs(2)).await;
        Ok(RequestApprovalResult {
            outcome: "unconfirmed".to_string(),
            confirmation_required: false,
            would_mutate: true,
            mutated: true,
            document_id: document_id.to_string(),
            url: Some(url.clone()),
            status: None,
            message: "The visible 'Send inn' action was activated; submission has not yet been confirmed. Inspect this document ID before retrying.".to_string(),
        })
    }
    .await;
    let mut result = result
        .with_context(|| format!("document {document_id}: inspect this ID before retrying"))?;
    if !result.mutated {
        return Ok(result);
    }
    // Read back on a fresh page. A click alone
    // is never evidence that the server accepted the submission.
    for _ in 0..4 {
        sleep(Duration::from_millis(750)).await;
        if let Ok(record) = get_documentation(document_id).await
            && matches!(
                record.status,
                DocumentationStatus::Submitted | DocumentationStatus::InReview
            )
            && verify_saved_documentation(&record, document_id, title, content, target).is_ok()
        {
            result.outcome = "requested".to_string();
            result.status = Some(record.status);
            result.message = "Submission status and saved document contents were confirmed on a fresh detail page.".to_string();
            return Ok(result);
        }
    }
    Ok(result)
}

pub async fn list_competency_goals() -> Result<Vec<CompetencyGoal>> {
    let page = plan_page().await?;

    async {
        let mut snapshot = page_snapshot(&page).await?;
        let mut goals = parse_goals_from_page_text(&snapshot.text);
        for _ in 0..20 {
            if goal_list_is_complete(&goals) {
                return Ok(goals);
            }
            sleep(Duration::from_millis(250)).await;
            snapshot = page_snapshot(&page).await?;
            goals = parse_goals_from_page_text(&snapshot.text);
        }
        Err(goal_list_error(&goals, &snapshot))
    }
    .await
}

#[derive(Debug, Clone, Deserialize)]
struct ExpandedGoalSnapshot {
    number: u8,
    status_count: Option<u32>,
    ready: bool,
    description: Option<String>,
    delmal: Vec<DelmalSnapshot>,
}

#[derive(Debug, Clone, Deserialize)]
struct DelmalSnapshot {
    title: String,
    status_count: Option<u32>,
}

struct ExpandedGoal {
    title: Option<String>,
    status_count: Option<u32>,
    description: Option<String>,
    delmal: Vec<Delmal>,
}

/// Shared plan-page lookup: `goalRoots(numbers)` maps each requested goal
/// number to its expansion trigger and panel root.
const GOAL_ROOTS_JS: &str = r#"
    const normalize = value => (value || '').replace(/\s+/g, ' ').trim();
    const goalRoots = numbers => {
        const roots = new Map();
        for (const button of document.querySelectorAll('main button.FExpantion-trigger')) {
            const heading = (button.innerText || '').split('\n').map(normalize).find(line => /^\d+\.\s/.test(line));
            const number = heading ? Number(heading.match(/^(\d+)\./)[1]) : null;
            if (numbers.includes(number) && !roots.has(number)) roots.set(number, { button, root: button.parentElement });
        }
        return roots;
    };
"#;

/// Expand the requested goals on the plan page in one pass and read their
/// delmål from the rendered "Delmål ( N )" list.
///
/// The list is read from the DOM because the goal description above it often
/// contains a bulleted "Forslag til oppgaver" list that is not the delmål.
async fn expand_goals(page: &Page, numbers: &[u8]) -> Result<Vec<ExpandedGoal>> {
    let wanted = serde_json::to_string(numbers)?;
    let found: Vec<u8> = page
        .evaluate(format!(
            r#"() => {{
                {GOAL_ROOTS_JS}
                const roots = goalRoots({wanted});
                for (const {{ button, root }} of roots.values()) {{
                    if (!root?.querySelector('.FExpantion-arrow-open')) button.click();
                }}
                return Array.from(roots.keys());
            }}"#
        ))
        .await?
        .into_value()?;
    if let Some(missing) = numbers.iter().find(|number| !found.contains(number)) {
        bail!("could not find competency goal {missing} on the plan page");
    }

    let snapshot_script = format!(
        r#"() => {{
            {GOAL_ROOTS_JS}
            const roots = goalRoots({wanted});
            return Array.from(roots.entries()).map(([number, {{ root }}]) => {{
                const content = root?.querySelector('.FExpantion-content');
                const delmal = Array.from(root?.querySelectorAll('[group="subGoals"]') || []).map(item => {{
                    const count = normalize(item.querySelector('small')?.innerText);
                    return {{ title: normalize(item.querySelector('p')?.innerText), status_count: /^\d+$/.test(count) ? Number(count) : null }};
                }}).filter(item => item.title);
                const countLine = (root?.querySelector('button.FExpantion-trigger')?.innerText || '').split('\n').map(normalize).find(line => /^\d+$/.test(line));
                const status_count = countLine ? Number(countLine) : null;
                // Structure renders before the per-goal/per-delmål counts arrive.
                const announced = Number((content?.innerText || '').match(/Delmål\s*\(\s*(\d+)\s*\)/)?.[1] || 0);
                const countsLoaded = status_count !== null && delmal.length >= announced && delmal.every(item => item.status_count !== null);
                return {{
                    number,
                    status_count,
                    ready: !!content && countsLoaded && (delmal.length > 0 || (root.innerText || '').includes('Se tilknyttede dokumentasjoner')),
                    description: content?.querySelector('.ql-editor')?.innerText?.replace(/\n\s*\n+/g, '\n').trim() || null,
                    delmal
                }};
            }});
        }}"#
    );
    let mut snapshots: Vec<ExpandedGoalSnapshot> = Vec::new();
    for _ in 0..30 {
        snapshots = page
            .evaluate(snapshot_script.as_str())
            .await?
            .into_value()?;
        if snapshots.iter().all(|snapshot| snapshot.ready) {
            break;
        }
        sleep(Duration::from_millis(150)).await;
    }

    let text = page_snapshot(page).await?.text;
    Ok(numbers
        .iter()
        .map(|&number| {
            let (title, status_count, text_delmal) =
                parse_expanded_goal_from_page_text(&text, number);
            let snapshot = snapshots.iter().find(|snapshot| snapshot.number == number);
            let delmal = match snapshot {
                Some(snapshot) if snapshot.ready || !snapshot.delmal.is_empty() => snapshot
                    .delmal
                    .iter()
                    .enumerate()
                    .map(|(index, item)| Delmal {
                        goal_number: number,
                        number: Some(index as u16 + 1),
                        title: item.title.clone(),
                        id: None,
                        status: None,
                        status_count: item.status_count,
                    })
                    .collect(),
                _ => text_delmal,
            };
            ExpandedGoal {
                title,
                status_count: snapshot
                    .and_then(|snapshot| snapshot.status_count)
                    .or(status_count),
                description: snapshot.and_then(|snapshot| snapshot.description.clone()),
                delmal,
            }
        })
        .collect())
}

pub async fn competency_goal(number: u8) -> Result<CompetencyGoalDetails> {
    if !(1..=21).contains(&number) {
        bail!("goal number must be between 1 and 21");
    }

    let page = plan_page().await?;

    async {
        let goal = expand_goals(&page, &[number])
            .await?
            .pop()
            .context("competency goal expansion returned no result")?;
        let attachments = competency_goal_attachment_snapshot(&page, number, None).await?;
        Ok(CompetencyGoalDetails {
            number,
            url: page.url().await?.unwrap_or_default(),
            page_title: page.get_title().await?.unwrap_or_default(),
            description: goal.description,
            title: goal.title,
            status_count: goal.status_count,
            delmal: goal.delmal,
            attachments,
        })
    }
    .await
}

async fn delmal_title(page: &Page, goal_number: u8, delmal_number: u16) -> Result<String> {
    let goal = expand_goals(page, &[goal_number])
        .await?
        .pop()
        .context("competency goal expansion returned no result")?;
    goal.delmal
        .into_iter()
        .find(|item| item.number == Some(delmal_number))
        .map(|item| item.title)
        .with_context(|| format!("could not find delmål {delmal_number} for goal {goal_number}"))
}

async fn delmal_attachments(
    goal_number: u8,
    delmal_number: u16,
) -> Result<Vec<AttachmentMetadata>> {
    let page = plan_page().await?;

    async {
        let title = delmal_title(&page, goal_number, delmal_number).await?;
        competency_goal_attachment_snapshot(&page, goal_number, Some(&title)).await
    }
    .await
}

pub async fn list_delmal(goal_number: Option<u8>) -> Result<Vec<Delmal>> {
    if let Some(number) = goal_number
        && !(1..=21).contains(&number)
    {
        bail!("goal number must be between 1 and 21");
    }

    // The documentation target picker is not read-only: opening a new-entry
    // form has been observed to create a blank draft. Read delmål from the
    // existing training-plan UI instead, expanding every goal on one page.
    let goal_numbers = goal_number.map_or_else(|| (1..=21).collect(), |number| vec![number]);
    let page = plan_page().await?;

    expand_goals(&page, &goal_numbers)
        .await
        .map(|goals| goals.into_iter().flat_map(|goal| goal.delmal).collect())
}

pub async fn get_delmal(goal_number: u8, delmal_number: u16) -> Result<Delmal> {
    if !(1..=21).contains(&goal_number) {
        bail!("goal number must be between 1 and 21");
    }
    let delmal = list_delmal(Some(goal_number))
        .await?
        .into_iter()
        .find(|item| item.number == Some(delmal_number));
    delmal.ok_or_else(|| {
        anyhow::anyhow!("could not find delmål {delmal_number} for goal {goal_number}")
    })
}

pub async fn list_half_year_tasks() -> Result<Vec<HalfYearTask>> {
    let page = half_year_page().await?;

    async {
        let snapshot = half_year_tasks_snapshot(&page).await?;
        Ok::<Vec<HalfYearTask>, anyhow::Error>(parse_half_year_tasks(snapshot))
    }
    .await
}

pub async fn get_half_year_task(ordinal: u8) -> Result<HalfYearTask> {
    if !(1..=6).contains(&ordinal) {
        bail!("half-year task ordinal must be between 1 and 6");
    }
    list_half_year_tasks()
        .await?
        .into_iter()
        .find(|task| task.ordinal == ordinal)
        .ok_or_else(|| anyhow::anyhow!("could not find half-year task {ordinal}"))
}

pub async fn list_feedback(document_id: &str) -> Result<Vec<FeedbackRecord>> {
    Ok(get_documentation(document_id).await?.feedback)
}

pub async fn get_feedback(document_id: &str, ordinal: u32) -> Result<FeedbackRecord> {
    if ordinal == 0 {
        bail!("feedback ordinal must be greater than zero");
    }
    list_feedback(document_id)
        .await?
        .into_iter()
        .find(|feedback| feedback.ordinal == ordinal)
        .ok_or_else(|| {
            anyhow::anyhow!("could not find feedback {ordinal} for document {document_id}")
        })
}

fn validate_attachment_source(source: &AttachmentSource) -> Result<()> {
    match source {
        AttachmentSource::Documentation { document_id }
        | AttachmentSource::Feedback { document_id, .. } => validate_documentation_id(document_id),
        AttachmentSource::CompetencyGoal { goal_number }
        | AttachmentSource::Delmal { goal_number, .. } => {
            if !(1..=21).contains(goal_number) {
                bail!("goal number must be between 1 and 21");
            }
            if let AttachmentSource::Delmal { delmal_number, .. } = source
                && *delmal_number == 0
            {
                bail!("delmal_number must be greater than zero");
            }
            Ok(())
        }
    }
}

fn attachment_list_result(
    source: AttachmentSource,
    attachments: Vec<AttachmentMetadata>,
) -> AttachmentList {
    let warnings = if attachments.is_empty() {
        vec![
            "No attachment controls were exposed by the current Fagbrev UI for this source."
                .to_string(),
        ]
    } else {
        Vec::new()
    };
    AttachmentList {
        source,
        attachments,
        warnings,
    }
}

pub async fn list_attachments(source: AttachmentSource) -> Result<AttachmentList> {
    validate_attachment_source(&source)?;
    match &source {
        AttachmentSource::Documentation { document_id } => Ok(attachment_list_result(
            source.clone(),
            get_documentation(document_id).await?.attachments,
        )),
        AttachmentSource::Feedback {
            document_id,
            feedback_ordinal,
        } => Ok(attachment_list_result(
            source.clone(),
            get_feedback(document_id, *feedback_ordinal)
                .await?
                .attachments,
        )),
        AttachmentSource::CompetencyGoal { goal_number } => Ok(attachment_list_result(
            source.clone(),
            competency_goal(*goal_number).await?.attachments,
        )),
        AttachmentSource::Delmal {
            goal_number,
            delmal_number,
        } => {
            let attachments = delmal_attachments(*goal_number, *delmal_number).await?;
            if attachments.is_empty() {
                bail!(
                    "the current Fagbrev UI does not expose an independent attachment control for this delmål"
                );
            }
            Ok(attachment_list_result(source.clone(), attachments))
        }
    }
}

fn attachment_click_script(
    source: &AttachmentSource,
    ordinal: u32,
    delmal_title: Option<&str>,
) -> Result<String> {
    if ordinal == 0 {
        bail!("attachment ordinal must be greater than zero");
    }
    let index = usize::try_from(ordinal - 1).context("attachment ordinal is too large")?;
    let extractor = "const attachment = (root, index) => { const items = Array.from(root?.querySelectorAll('.FFileViewerBtn') || []); const item = items[index]; if (!item) return false; (item.matches('a,button') ? item : item.querySelector('a,button') || item).click(); return true; };";
    match source {
        AttachmentSource::Documentation { .. } => Ok(format!(
            r#"() => {{
            {extractor}
            const panelButton = Array.from(document.querySelectorAll('main button')).find(button => (button.innerText || '').trim().startsWith('Vedlegg ('));
            return attachment(panelButton?.closest('.FExpantion'), {index});
        }}"#
        )),
        AttachmentSource::Feedback {
            feedback_ordinal, ..
        } => {
            let feedback_index = feedback_ordinal
                .checked_sub(1)
                .context("feedback ordinal must be greater than zero")?;
            Ok(format!(
                r#"() => {{
                {extractor}
                const card = Array.from(document.querySelectorAll('main .vcard')).find(element => Array.from(element.querySelectorAll('h3')).some(heading => heading.innerText.trim() === 'Tilbakemeldinger'));
                const entries = Array.from(card?.querySelectorAll('.divide-y > div') || []).filter(item => (item.querySelector('p')?.innerText || '').trim());
                return attachment(entries[{feedback_index}], {index});
            }}"#
            ))
        }
        AttachmentSource::CompetencyGoal { goal_number } => Ok(format!(
            r#"() => {{
            {extractor}
            const button = Array.from(document.querySelectorAll('main button')).find(element => new RegExp('(?:^|\\s){}\\.\\s').test((element.innerText || '').replace(/\s+/g, ' ').trim()));
            return attachment(button?.parentElement, {index});
        }}"#,
            goal_number
        )),
        AttachmentSource::Delmal { goal_number, .. } => {
            let title = delmal_title.context("delmål title is required for attachment download")?;
            let title = serde_json::to_string(title)?;
            Ok(format!(
                r#"() => {{
                {extractor}
                const button = Array.from(document.querySelectorAll('main button')).find(element => new RegExp('(?:^|\\s){}\\.\\s').test((element.innerText || '').replace(/\s+/g, ' ').trim()));
                const root = button?.parentElement;
                const target = {title};
                const items = Array.from(root?.querySelectorAll('.FFileViewerBtn') || []).filter(element => {{
                    let node = element.parentElement;
                    while (node && node !== root) {{
                        if ((node.innerText || '').replace(/\s+/g, ' ').trim().includes(target)) return true;
                        node = node.parentElement;
                    }}
                    return false;
                }});
                const item = items[{index}];
                if (!item) return false;
                (item.matches('a,button') ? item : item.querySelector('a,button') || item).click();
                return true;
            }}"#,
                goal_number
            ))
        }
    }
}

async fn wait_for_download(download_dir: &Path) -> Result<PathBuf> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let mut candidates = Vec::new();
        for entry in fs::read_dir(download_dir)? {
            let path = entry?.path();
            if path.is_file()
                && path
                    .extension()
                    .is_none_or(|extension| extension != "crdownload")
            {
                candidates.push(path);
            }
        }
        if candidates.len() == 1 {
            if fs::metadata(&candidates[0])?.len() > MAX_ATTACHMENT_BYTES {
                bail!("attachment exceeds the {MAX_ATTACHMENT_BYTES} byte download limit");
            }
            return Ok(candidates.remove(0));
        }
        if candidates.len() > 1 {
            bail!("attachment download produced more than one file");
        }
        if tokio::time::Instant::now() >= deadline {
            bail!(
                "the visible attachment control did not produce a completed download within 30 seconds"
            );
        }
        sleep(Duration::from_millis(250)).await;
    }
}

async fn download_from_page(
    page: &Page,
    source: &AttachmentSource,
    ordinal: u32,
    delmal_title: Option<&str>,
    output_path: &Path,
    overwrite: bool,
) -> Result<u64> {
    let parent = output_path
        .parent()
        .context("output_path has no parent directory")?;
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before the Unix epoch")?
        .as_nanos();
    let download_dir = parent.join(format!(".fagbrev-download-{}-{suffix}", std::process::id()));
    fs::create_dir(&download_dir).with_context(|| {
        format!(
            "could not create temporary download directory {}",
            download_dir.display()
        )
    })?;
    let result = async {
        session::allow_downloads(&download_dir).await?;
        let clicked: bool = page
            .evaluate(attachment_click_script(source, ordinal, delmal_title)?)
            .await?
            .into_value()?;
        if !clicked {
            bail!("the selected attachment control is not exposed by the current Fagbrev UI");
        }
        wait_for_download(&download_dir).await
    }
    .await;
    let result = match result {
        Ok(temp) => finalize_download(&temp, output_path, overwrite),
        Err(error) => Err(error),
    };
    let _ = fs::remove_dir_all(&download_dir);
    result
}

pub async fn download_attachment(
    source: AttachmentSource,
    ordinal: u32,
    output_path: &str,
    overwrite: bool,
) -> Result<AttachmentDownloadResult> {
    validate_attachment_source(&source)?;
    let output_path = validate_output_path(output_path, overwrite)?;
    let available = list_attachments(source.clone()).await?;
    let attachment = available
        .attachments
        .iter()
        .find(|attachment| attachment.ordinal == ordinal)
        .with_context(|| format!("could not find attachment {ordinal} for the selected source"))?;
    let metadata = attachment.clone();
    let mut delmal_title_value = None;
    let page = match &source {
        AttachmentSource::Documentation { document_id }
        | AttachmentSource::Feedback { document_id, .. } => {
            let page = open_page(&format!("{DOCUMENTATION_URL}/{document_id}")).await?;
            wait_for_text(&page, "Sist endret:").await?;
            wait_for_feedback_section(&page).await?;
            let _ = click_documentation_expansion(&page, "Vedlegg (").await?;
            page
        }
        AttachmentSource::CompetencyGoal { goal_number } => {
            let page = plan_page().await?;
            expand_goals(&page, &[*goal_number]).await?;
            page
        }
        AttachmentSource::Delmal {
            goal_number,
            delmal_number,
        } => {
            let page = plan_page().await?;
            delmal_title_value = Some(delmal_title(&page, *goal_number, *delmal_number).await?);
            page
        }
    };
    let result = download_from_page(
        &page,
        &source,
        ordinal,
        delmal_title_value.as_deref(),
        &output_path,
        overwrite,
    )
    .await;

    result.map(|bytes_written| AttachmentDownloadResult {
        source: source.clone(),
        attachment_ordinal: ordinal,
        name: metadata.name,
        mime_type: metadata.mime_type,
        output_path: output_path.display().to_string(),
        bytes_written,
        overwritten: overwrite,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        DASHBOARD_EMPTY_SETTLE, DashboardSnapshot, DocumentationDetailSnapshot,
        DocumentationRowSnapshot, DocumentationTableReadiness, FeedbackSnapshot,
        HalfYearTaskSnapshot, PageSnapshot, SETTLE, dashboard_overview_from_snapshot,
        dashboard_settle, delete_unsupported_result, documentation_list_url,
        documentation_page_size_for_limit, documentation_record_from_detail,
        documentation_status_from_ui, documentation_table_is_empty, goal_list_error,
        goal_list_is_complete, parse_documentation_rows, parse_expanded_goal_from_page_text,
        parse_feedback, parse_goals_from_page_text, parse_half_year_tasks,
        validate_documentation_target,
    };
    use crate::data::{CompetencyGoalReference, Delmal, DocumentationStatus, DocumentationTarget};

    #[test]
    fn parses_dashboard_progress_and_counts() {
        let overview = dashboard_overview_from_snapshot(DashboardSnapshot {
            url: "https://fagbrev.io/l".to_string(),
            text: "Hei! Du har fullført 38\u{a0}% av læretiden din. 100 % oppmøte".to_string(),
            signed_in: true,
            counts: vec![
                ("Må rettes".to_string(), 1),
                ("Sendt".to_string(), 0),
                ("Godkjent".to_string(), 14),
            ],
            ..DashboardSnapshot::default()
        });

        assert_eq!(overview.progress_percent, Some(38));
        assert_eq!(overview.needs_correction, Some(1));
        assert_eq!(overview.in_review, Some(0));
        assert_eq!(overview.approved, Some(14));
    }

    #[test]
    fn dashboard_placeholders_must_hold_longer_than_loaded_data() {
        let mut snapshot = DashboardSnapshot::default();
        assert_eq!(dashboard_settle(&snapshot), None);
        snapshot.signed_in = true;
        snapshot.counts = vec![("Godkjent".to_string(), 0)];
        assert_eq!(dashboard_settle(&snapshot), Some(DASHBOARD_EMPTY_SETTLE));
        snapshot.counts[0].1 = 14;
        assert_eq!(dashboard_settle(&snapshot), Some(DASHBOARD_EMPTY_SETTLE));
        snapshot.upcoming.push(crate::data::UpcomingItem {
            title: "Samtale".to_string(),
            when: None,
        });
        snapshot.waiting.push(crate::data::WaitingItem {
            text: "Må rettes".to_string(),
            url: String::new(),
        });
        assert_eq!(dashboard_settle(&snapshot), Some(SETTLE));
    }

    #[test]
    fn hidden_dashboard_widgets_are_unknown_rather_than_zero() {
        let overview = dashboard_overview_from_snapshot(DashboardSnapshot::default());
        assert_eq!(overview.progress_percent, None);
        assert_eq!(overview.needs_correction, None);
    }

    #[test]
    fn parses_goals_from_accessible_page_text() {
        let goals = parse_goals_from_page_text(
            "1\n1. Planlegge, utvikle og dokumentere løsninger\n0\n4. Planlegge systemer for datainnsamling",
        );

        assert_eq!(goals.len(), 2);
        assert_eq!(goals[0].number, 1);
        assert_eq!(goals[1].status_count, 0);
    }

    #[test]
    fn parses_goals_when_the_ui_renders_counts_after_headings() {
        let goals = parse_goals_from_page_text(
            "1. Planlegge, utvikle og dokumentere løsninger\n3\n2. Planlegge og vurdere brukervennlighet\n0",
        );

        assert_eq!(goals.len(), 2);
        assert_eq!(goals[0].number, 1);
        assert_eq!(goals[0].status_count, 3);
        assert_eq!(goals[1].number, 2);
        assert_eq!(goals[1].status_count, 0);
    }

    #[test]
    fn detects_empty_or_partial_goal_results_instead_of_accepting_them() {
        let snapshot = PageSnapshot {
            title: "Fagbrev - Læreplanmål".to_string(),
            url: "https://fagbrev.io/l/laereplanmal".to_string(),
            text: "KOMPETANSEMÅL".to_string(),
        };
        let error = goal_list_error(&[], &snapshot);

        assert!(!goal_list_is_complete(&[]));
        assert!(
            error
                .to_string()
                .contains("could not parse the 21 competency goals")
        );
    }

    #[test]
    fn chooses_the_smallest_supported_documentation_page_size_for_a_limit() {
        assert_eq!(documentation_page_size_for_limit(1), 6);
        assert_eq!(documentation_page_size_for_limit(6), 6);
        assert_eq!(documentation_page_size_for_limit(7), 12);
        assert_eq!(documentation_page_size_for_limit(20), 24);
        assert_eq!(documentation_page_size_for_limit(200), 200);
        assert_eq!(documentation_page_size_for_limit(201), 200);
    }

    #[test]
    fn parses_expanded_goal_bullets_and_joins_wrapped_text() {
        let (title, status_count, delmal) = parse_expanded_goal_from_page_text(
            "1\n1. Parent goal\nPlanlegging:\n * First activity continued\n   text\n * Second activity\nUtvikling:\n * Third activity\nGjennom hele prosessen kan lærlingen bruke interne rutiner.\nSe tilknyttede dokumentasjoner (1)\n2\n2. Next goal",
            1,
        );

        assert_eq!(title.as_deref(), Some("Parent goal"));
        assert_eq!(status_count, Some(1));
        assert_eq!(delmal.len(), 3);
        assert_eq!(delmal[0].number, Some(1));
        assert_eq!(delmal[0].title, "First activity continued text");
        assert_eq!(delmal[2].goal_number, 1);
    }

    #[test]
    fn prefers_the_rendered_delmal_list_over_suggested_task_bullets() {
        let (title, status_count, delmal) = parse_expanded_goal_from_page_text(
            "0\n12. Beskrive krav til infrastruktur\n\nForslag til oppgaver:\n * Lage og dokumentere nettverkskisse\n * Foreslå og begrunne mulige tilpasninger\n\nDelmål ( 3 )\n\n0\n\nForklare forskjeller på skytjenester og on-premise løsninger\n\n2\n\nLage og dokumentere nettverkskisse\n\n0\n\nDokumentere infrastrukturstandarder\n\nSe tilknyttede dokumentasjoner (0)\nNy dokumentasjon\n0\n13. Next goal",
            12,
        );

        assert_eq!(title.as_deref(), Some("Beskrive krav til infrastruktur"));
        assert_eq!(status_count, Some(0));
        let titles = delmal
            .iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            titles,
            [
                "Forklare forskjeller på skytjenester og on-premise løsninger",
                "Lage og dokumentere nettverkskisse",
                "Dokumentere infrastrukturstandarder",
            ]
        );
        assert_eq!(delmal[1].number, Some(2));
        assert_eq!(delmal[1].status_count, Some(2));
    }

    #[test]
    fn documentation_list_url_always_resets_search_state() {
        assert_eq!(
            documentation_list_url(1, 100, None, None),
            "https://fagbrev.io/l/dokumentasjon?size=100&p=1&q="
        );
        assert_eq!(
            documentation_list_url(2, 6, Some(" mål 12&x "), Some("Må rettes")),
            "https://fagbrev.io/l/dokumentasjon?size=6&p=2&q=m%C3%A5l%2012%26x&status=M%C3%A5%20rettes"
        );
    }

    #[test]
    fn raw_string_scripts_do_not_double_escape_regex_literals() {
        // Inside r#"..."# a `\\s` reaches JavaScript as a literal backslash,
        // which silently broke target matching in the documentation picker.
        let source = include_str!("browser.rs");
        for script in source.split("r#\"").skip(1) {
            let script = script.split("\"#").next().unwrap_or_default();
            for pattern in ["/\\\\s", "/^(\\\\d", "(\\\\d+)\\\\."] {
                assert!(
                    !script.contains(pattern),
                    "double-escaped regex {pattern} in raw script"
                );
            }
        }
    }

    #[test]
    fn parses_documentation_rows_with_real_ids_and_ui_statuses() {
        let rows = parse_documentation_rows(vec![
            DocumentationRowSnapshot {
                id: Some("realApprovedId".to_string()),
                url: Some("/l/dokumentasjon/realApprovedId".to_string()),
                title: Some("Approved work".to_string()),
                updated_at: Some("03.06.2026 10:00".to_string()),
                status_icon: Some("check-circle".to_string()),
                status_color: Some("bg-positive".to_string()),
            },
            DocumentationRowSnapshot {
                id: Some("realCorrectionId".to_string()),
                url: Some("/l/dokumentasjon/realCorrectionId".to_string()),
                title: Some("Needs correction".to_string()),
                updated_at: Some("23.06.2026 13:17".to_string()),
                status_icon: Some("edit-2".to_string()),
                status_color: Some("bg-negative".to_string()),
            },
            DocumentationRowSnapshot {
                id: Some("realDraftId".to_string()),
                url: Some("/l/dokumentasjon/realDraftId".to_string()),
                title: Some("Draft".to_string()),
                updated_at: Some("11.09.2026 10:24".to_string()),
                status_icon: Some("edit".to_string()),
                status_color: Some("bg-dark".to_string()),
            },
        ]);

        assert_eq!(rows[0].id.as_deref(), Some("realApprovedId"));
        assert_eq!(rows[0].status, DocumentationStatus::Approved);
        assert_eq!(rows[1].status, DocumentationStatus::NeedsCorrection);
        assert_eq!(rows[2].status, DocumentationStatus::Draft);
        assert_eq!(
            documentation_status_from_ui(Some("unknown"), None, None),
            DocumentationStatus::Unknown
        );
    }

    #[test]
    fn accepts_a_rendered_empty_documentation_page() {
        let readiness = DocumentationTableReadiness {
            has_table: true,
            linked_rows: 0,
            body_text: "Ingen dokumentasjoner funnet.".to_string(),
        };

        assert_eq!(documentation_table_is_empty(&readiness), Some(true));
        assert_eq!(
            documentation_table_is_empty(&DocumentationTableReadiness {
                has_table: true,
                linked_rows: 0,
                body_text: "Søk\nLaster inn".to_string(),
            }),
            None
        );
    }

    #[test]
    fn parses_documentation_detail_content_attachments_and_targets() {
        let record = documentation_record_from_detail(
            "realDocumentId".to_string(),
            "https://fagbrev.io/l/dokumentasjon/realDocumentId".to_string(),
            DocumentationDetailSnapshot {
                title: Some("My documentation".to_string()),
                status_label: Some("Godkjent".to_string()),
                updated_at: Some("03.06.2026".to_string()),
                content_text: Some("Visible documentation text".to_string()),
                content_html: Some("<p>Visible documentation text</p>".to_string()),
                attachments: vec![crate::data::AttachmentMetadata {
                    ordinal: 1,
                    name: Some("evidence.docx".to_string()),
                    url: None,
                    mime_type: None,
                    size_bytes: None,
                }],
                target_text: Some(
                    "LÆREPLAN\nLæreplan i IT-utviklerfaget\nKompetansemål og vurdering vg3 IT-utviklerfaget\n1 mål og 1 delmål\n15. Feilsøke kode\nDokumentere virksomhetens rutiner for feilsøking\n1 dok.".to_string(),
                ),
                feedback: vec![],
            },
        );

        assert_eq!(record.id.as_deref(), Some("realDocumentId"));
        assert_eq!(record.status, DocumentationStatus::Approved);
        assert_eq!(
            record.content.as_deref(),
            Some("Visible documentation text")
        );
        assert_eq!(
            record.content_html.as_deref(),
            Some("<p>Visible documentation text</p>")
        );
        assert_eq!(record.attachments[0].name.as_deref(), Some("evidence.docx"));
        assert_eq!(record.attachments[0].ordinal, 1);
        let target = record.target_summary.expect("target summary");
        assert_eq!(target.competency_goals[0].number, 15);
        assert_eq!(target.delmal[0].id, None);
        assert_eq!(
            target.delmal[0].title,
            "Dokumentere virksomhetens rutiner for feilsøking"
        );
    }

    #[test]
    fn parses_half_year_task_fixture_with_ui_ordinals_and_counts() {
        let tasks = parse_half_year_tasks(vec![
            HalfYearTaskSnapshot {
                ordinal: 1,
                title: "Etikk, lovverk og yrkesutøvelse".to_string(),
                task_text: Some("Planlegg, gjennomfør, dokumenter og evaluer.".to_string()),
                status_label: None,
                status_icon: None,
                status_color: None,
                documentation_count: Some(2),
                linked_documentation: vec![crate::data::LinkedDocumentationSummary {
                    id: Some("doc-1".to_string()),
                    title: Some("Etikk i praksis".to_string()),
                    status: Some(DocumentationStatus::Approved),
                }],
            },
            HalfYearTaskSnapshot {
                ordinal: 6,
                title: "Minifagprøve".to_string(),
                task_text: None,
                status_label: Some("Godkjent".to_string()),
                status_icon: Some("check-circle".to_string()),
                status_color: Some("bg-positive".to_string()),
                documentation_count: Some(1),
                linked_documentation: vec![],
            },
        ]);

        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].ordinal, 1);
        assert_eq!(tasks[0].documentation_count, Some(2));
        assert_eq!(
            tasks[0].linked_documentation[0].id.as_deref(),
            Some("doc-1")
        );
        assert_eq!(tasks[0].status, None);
        assert_eq!(tasks[1].status, Some(DocumentationStatus::Approved));
        assert_eq!(tasks[1].task_text, None);
    }

    #[test]
    fn parses_feedback_fixture_without_avatar_or_other_private_data() {
        let feedback = parse_feedback(
            "realDocumentId",
            vec![FeedbackSnapshot {
                status_label: Some("Godkjent".to_string()),
                status_icon: Some("check-circle".to_string()),
                status_color: Some("bg-positive".to_string()),
                author: Some("Kari Nordmann".to_string()),
                timestamp: Some("20.06.2026 11:08".to_string()),
                text: "Bra dokumentasjon.".to_string(),
                attachments: vec![],
            }],
        );

        assert_eq!(feedback.len(), 1);
        assert_eq!(feedback[0].ordinal, 1);
        assert_eq!(feedback[0].document_id, "realDocumentId");
        assert_eq!(feedback[0].status, Some(DocumentationStatus::Approved));
        assert_eq!(feedback[0].author.as_deref(), Some("Kari Nordmann"));
        assert_eq!(feedback[0].timestamp.as_deref(), Some("20.06.2026 11:08"));
        assert_eq!(feedback[0].text, "Bra dokumentasjon.");
        assert!(feedback[0].attachments.is_empty());
    }

    #[test]
    fn validates_write_targets_without_browser_access() {
        let valid = DocumentationTarget {
            competency_goal: Some(CompetencyGoalReference {
                number: 15,
                title: None,
                id: None,
            }),
            delmal: Some(Delmal {
                goal_number: 15,
                number: Some(1),
                title: "Dokumentere rutiner".to_string(),
                id: None,
                status: None,
                status_count: None,
            }),
        };
        assert!(validate_documentation_target(&valid).is_ok());

        let mismatched = DocumentationTarget {
            delmal: Some(Delmal {
                goal_number: 14,
                number: Some(1),
                title: "Dokumentere rutiner".to_string(),
                ..valid.delmal.clone().expect("delmål")
            }),
            ..valid.clone()
        };
        assert!(validate_documentation_target(&mismatched).is_err());

        let missing_ordinal = DocumentationTarget {
            delmal: Some(Delmal {
                number: None,
                ..valid.delmal.expect("delmål")
            }),
            competency_goal: None,
        };
        assert!(validate_documentation_target(&missing_ordinal).is_err());
    }

    #[test]
    fn verifies_saved_record_and_rejects_untrusted_results() {
        use crate::data::{DocumentationRecord, DocumentationTargetSummary};
        let goal = CompetencyGoalReference {
            number: 12,
            title: None,
            id: None,
        };
        let target = DocumentationTarget {
            competency_goal: Some(goal.clone()),
            delmal: None,
        };
        let record = DocumentationRecord {
            id: Some("doc123".into()),
            url: Some("https://fagbrev.io/l/dokumentasjon/doc123".into()),
            title: Some("Tittel".into()),
            content: Some("Linje 1\nLinje 2".into()),
            target_summary: Some(DocumentationTargetSummary {
                competency_goals: vec![goal],
                ..Default::default()
            }),
            ..Default::default()
        };
        let verify = |record: &DocumentationRecord| {
            super::verify_saved_documentation(
                record,
                "doc123",
                "Tittel",
                "Linje 1\nLinje 2",
                &target,
            )
        };
        assert!(verify(&record).is_ok());
        let mut changed = record.clone();
        changed.content = None;
        assert!(verify(&changed).is_err());
        changed.content = Some("annet".into());
        assert!(verify(&changed).is_err());
        changed = record.clone();
        changed.title = Some("Ingen tittel".into());
        assert!(verify(&changed).is_err());
        changed = record.clone();
        changed.id = Some("wrong".into());
        assert!(verify(&changed).is_err());
        changed = record.clone();
        changed.url = Some("https://fagbrev.io/l/dokumentasjon/wrong".into());
        assert!(verify(&changed).is_err());
        changed = record.clone();
        changed.target_summary = None;
        assert!(verify(&changed).is_err());
        changed = record.clone();
        changed
            .target_summary
            .as_mut()
            .unwrap()
            .competency_goals
            .push(CompetencyGoalReference {
                number: 5,
                title: None,
                id: None,
            });
        assert!(verify(&changed).is_err());
        assert_eq!(
            documentation_status_from_ui(Some("Sendt"), None, None),
            DocumentationStatus::Submitted
        );
    }

    #[tokio::test]
    async fn browser_write_methods_refuse_without_confirmation() {
        let target = DocumentationTarget::default();
        let submit_error = super::submit_documentation("title", "content", &target, false)
            .await
            .expect_err("unconfirmed submit must stop before browser access");
        assert!(submit_error.to_string().contains("--confirm"));

        let approval_error =
            super::request_approval("document-123", "title", "content", &target, false)
                .await
                .expect_err("unconfirmed approval must stop before browser access");
        assert!(approval_error.to_string().contains("--confirm"));

        let update_error = super::update_documentation(
            "document-123",
            "title",
            "content",
            None,
            "11.09.2026",
            false,
        )
        .await
        .expect_err("unconfirmed update must stop before browser access");
        assert!(update_error.to_string().contains("--confirm"));

        let delete_error = super::delete_documentation(
            "document-123",
            DocumentationStatus::Draft,
            "11.09.2026",
            false,
        )
        .await
        .expect_err("unconfirmed delete must stop before browser access");
        assert!(delete_error.to_string().contains("--confirm"));
    }

    #[test]
    fn unsupported_delete_result_is_structured_and_non_mutating() {
        let result = delete_unsupported_result(
            "draft-123",
            DocumentationStatus::Draft,
            "11.09.2026",
            DocumentationStatus::Draft,
        );

        assert_eq!(result.outcome, "unsupported");
        assert!(!result.would_mutate);
        assert!(!result.mutated);
        assert!(result.message.contains("clearly labelled delete action"));
    }
}
