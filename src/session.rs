//! The browser behind one CLI command.
//!
//! The first page a command opens launches Chrome; later pages reuse it, and
//! `shutdown` closes it once, however the command ended. A lock file keeps two
//! commands from fighting over the same browser profile.

use std::{
    env,
    fmt::{self, Display},
    fs::{self, File, TryLockError},
    io::IsTerminal,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use chromiumoxide::{
    Browser, Page,
    browser::BrowserConfig,
    cdp::browser_protocol::browser::{SetDownloadBehaviorBehavior, SetDownloadBehaviorParams},
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    sync::Mutex,
    task::JoinHandle,
    time::{sleep, timeout},
};

use crate::paths;

/// How long a page may take to show what a read needs.
pub const PAGE_WAIT: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(100);
const LOCK_WAIT: Duration = Duration::from_secs(60);
const CLOSE_WAIT: Duration = Duration::from_secs(5);
/// The login form must stay up this long before it counts as logged out, so a
/// redirect in progress is not mistaken for one.
const LOGIN_FORM_SETTLE: Duration = Duration::from_millis(1500);

pub const SNAPSHOT_JS: &str = "() => ({ title: document.title, url: window.location.href, text: document.body ? document.body.innerText : '' })";

struct Session {
    browser: Browser,
    handler: JoinHandle<()>,
    page: Option<Page>,
    /// False when attached to someone else's browser over `FAGBREV_CDP_URL`.
    owned: bool,
    _lock: Option<File>,
}

static SESSION: Mutex<Option<Session>> = Mutex::const_new(None);

/// The saved profile has no valid Fagbrev login.
#[derive(Debug)]
pub struct NotLoggedIn;

impl Display for NotLoggedIn {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("not logged in to Fagbrev.io; run `fagbrev login`")
    }
}

impl std::error::Error for NotLoggedIn {}

pub fn is_not_logged_in(error: &anyhow::Error) -> bool {
    error.downcast_ref::<NotLoggedIn>().is_some()
        || error.chain().any(|cause| cause.is::<NotLoggedIn>())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageSnapshot {
    pub title: String,
    pub url: String,
    pub text: String,
}

/// Open `url` in a headless browser, replacing the page this command had open.
pub async fn open_page(url: &str) -> Result<Page> {
    open(url, false).await
}

/// Open `url` in a visible browser window.
pub async fn open_window(url: &str) -> Result<Page> {
    open(url, true).await
}

async fn open(url: &str, headful: bool) -> Result<Page> {
    let mut guard = SESSION.lock().await;
    if guard.is_none() {
        *guard = Some(start(headful).await?);
    }
    let session = guard.as_mut().context("the browser is not running")?;
    let page = session
        .browser
        .new_page(url)
        .await
        .with_context(|| format!("could not open {url}"))?;
    if let Some(previous) = session.page.replace(page.clone()) {
        close_page(previous).await;
    }
    Ok(page)
}

async fn start(headful: bool) -> Result<Session> {
    if let Ok(cdp_url) = env::var("FAGBREV_CDP_URL") {
        if cdp_url.trim().is_empty() {
            bail!("FAGBREV_CDP_URL is set but empty");
        }
        tracing::info!(%cdp_url, "attaching to an existing browser over CDP");
        let (browser, handler) = Browser::connect(cdp_url).await?;
        return Ok(Session {
            browser,
            handler: spawn_handler(handler),
            page: None,
            owned: false,
            _lock: None,
        });
    }

    let lock = lock_profile().await?;
    // Reading takes seconds; `shutdown` takes the note away again.
    if !headful && std::io::stderr().is_terminal() {
        eprint!("Reading Fagbrev.io...");
    }
    let (browser, handler) = Browser::launch(browser_config(headful)?)
        .await
        .map_err(|error| {
            anyhow::anyhow!(
                "could not launch Chrome: {error}. Check that Chrome or Chromium is installed (or set FAGBREV_BROWSER_EXECUTABLE) and that no other Chrome is using the Fagbrev profile"
            )
        })?;
    Ok(Session {
        browser,
        handler: spawn_handler(handler),
        page: None,
        owned: true,
        _lock: Some(lock),
    })
}

/// Wait for the profile: a second command runs after the first instead of
/// failing on Chrome's own profile lock. The OS drops the lock if we die.
async fn lock_profile() -> Result<File> {
    let directory = paths::data_dir()?;
    fs::create_dir_all(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    let path = directory.join("browser.lock");
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("could not open {}", path.display()))?;
    let deadline = Instant::now() + LOCK_WAIT;
    let mut announced = false;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::Error(error)) => {
                return Err(error).with_context(|| format!("could not lock {}", path.display()));
            }
            Err(TryLockError::WouldBlock) if Instant::now() >= deadline => {
                bail!("another fagbrev command is still using the browser profile; try again later")
            }
            Err(TryLockError::WouldBlock) => {
                if !announced {
                    tracing::info!("waiting for another fagbrev command to finish");
                    announced = true;
                }
                sleep(POLL).await;
            }
        }
    }
}

fn browser_config(headful: bool) -> Result<BrowserConfig> {
    let profile = paths::profile_dir()?;
    fs::create_dir_all(&profile)
        .with_context(|| format!("could not create browser profile at {}", profile.display()))?;

    let mut builder = BrowserConfig::builder()
        .user_data_dir(profile)
        .port(0)
        .window_size(1280, 900)
        // The default emulates 800x600, where the site drops parts of its pages.
        .viewport(None)
        .args([
            "--disable-background-timer-throttling",
            "--disable-backgrounding-occluded-windows",
            "--disable-renderer-backgrounding",
        ]);
    if let Ok(executable) = env::var("FAGBREV_BROWSER_EXECUTABLE") {
        builder = builder.chrome_executable(executable);
    }
    if headful {
        builder = builder.with_head();
    }
    builder
        .build()
        .map_err(|error| anyhow::anyhow!("could not configure Chrome: {error}"))
}

fn spawn_handler(mut handler: chromiumoxide::Handler) -> JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(event) = handler.next().await {
            if let Err(error) = event {
                tracing::debug!(%error, "browser handler stopped");
                break;
            }
        }
    })
}

async fn close_page(page: Page) {
    if !matches!(timeout(CLOSE_WAIT, page.close()).await, Ok(Ok(_))) {
        tracing::debug!("could not close a browser page");
    }
}

/// Close what this process opened. Safe to call when nothing was opened.
pub async fn shutdown() {
    let Some(mut session) = SESSION.lock().await.take() else {
        return;
    };
    if session.owned {
        let closed = timeout(CLOSE_WAIT, async {
            session.browser.close().await?;
            session.browser.wait().await?;
            Ok::<(), anyhow::Error>(())
        })
        .await;
        if !matches!(closed, Ok(Ok(()))) {
            let _ = session.browser.kill().await;
        }
    } else if let Some(page) = session.page.take() {
        close_page(page).await;
    }
    session.handler.abort();
    if std::io::stderr().is_terminal() {
        eprint!("\r\x1b[2K");
    }
}

/// Let the open page save downloads into `directory`.
pub async fn allow_downloads(directory: &Path) -> Result<()> {
    let guard = SESSION.lock().await;
    let session = guard.as_ref().context("the browser is not running")?;
    session
        .browser
        .execute(
            SetDownloadBehaviorParams::builder()
                .behavior(SetDownloadBehaviorBehavior::Allow)
                .download_path(directory.to_string_lossy())
                .build()
                .map_err(|error| anyhow::anyhow!(error))?,
        )
        .await?;
    Ok(())
}

pub async fn page_snapshot(page: &Page) -> Result<PageSnapshot> {
    Ok(page.evaluate(SNAPSHOT_JS).await?.into_value()?)
}

fn is_login_form(snapshot: &PageSnapshot) -> bool {
    let path = snapshot
        .url
        .split_once("fagbrev.io")
        .map_or("", |(_, path)| path);
    path.starts_with("/login")
        && snapshot
            .text
            .to_lowercase()
            .contains("telefon eller e-post")
}

/// Poll `script` until `ready` accepts its value.
///
/// Evaluation errors are retried: a page that is still navigating has no
/// context to evaluate in. A login form that stays up ends the wait early.
pub async fn wait_for<T: DeserializeOwned>(
    page: &Page,
    what: &str,
    limit: Duration,
    script: &str,
    mut ready: impl FnMut(&T) -> bool,
) -> Result<T> {
    let deadline = Instant::now() + limit;
    let mut login_form_since = None;
    loop {
        let last_error = match page.evaluate(script).await {
            Ok(result) => match result.into_value::<T>() {
                Ok(value) if ready(&value) => return Ok(value),
                Ok(_) => None,
                Err(error) => Some(error.to_string()),
            },
            Err(error) => Some(error.to_string()),
        };
        if page_snapshot(page).await.is_ok_and(|s| is_login_form(&s)) {
            let since = *login_form_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= LOGIN_FORM_SETTLE {
                return Err(NotLoggedIn.into());
            }
        } else {
            login_form_since = None;
        }
        if Instant::now() >= deadline {
            let url = page_snapshot(page)
                .await
                .map_or_else(|_| String::new(), |s| s.url);
            let detail = last_error.map_or_else(String::new, |error| format!(" ({error})"));
            bail!(
                "timed out waiting for {what} on {url}{detail}; Fagbrev.io may be slow or its layout may have changed"
            );
        }
        sleep(POLL).await;
    }
}

/// Poll `script` until its value has stayed the same for as long as `settle`
/// asks of that value; `None` means it is not an answer yet.
///
/// Fagbrev.io paints zeros and empty lists before its data arrives, so a value
/// that looks like that has to hold for longer before it is believed.
pub async fn wait_for_stable<T: DeserializeOwned + Clone + PartialEq>(
    page: &Page,
    what: &str,
    limit: Duration,
    script: &str,
    settle: impl Fn(&T) -> Option<Duration>,
) -> Result<T> {
    let mut held: Option<(T, Instant)> = None;
    wait_for(page, what, limit, script, |value: &T| {
        let since = match &held {
            Some((previous, since)) if previous == value => *since,
            _ => held.insert((value.clone(), Instant::now())).1,
        };
        settle(value).is_some_and(|settle| since.elapsed() >= settle)
    })
    .await
}

pub async fn wait_for_text(page: &Page, needle: &str) -> Result<PageSnapshot> {
    wait_for(
        page,
        &format!("{needle:?}"),
        PAGE_WAIT,
        SNAPSHOT_JS,
        |snapshot: &PageSnapshot| snapshot.text.contains(needle),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_login_route_counts_as_logged_out() {
        let snapshot = |url: &str, text: &str| PageSnapshot {
            url: url.to_string(),
            text: text.to_string(),
            ..PageSnapshot::default()
        };
        assert!(is_login_form(&snapshot(
            "https://fagbrev.io/login",
            "Telefon eller e-post"
        )));
        assert!(!is_login_form(&snapshot(
            "https://fagbrev.io/l",
            "Telefon eller e-post"
        )));
        assert!(!is_login_form(&snapshot("https://fagbrev.io/login", "")));
    }

    #[test]
    fn a_wrapped_login_error_is_still_recognised() {
        let error = anyhow::Error::from(NotLoggedIn).context("could not read goal 3");
        assert!(is_not_logged_in(&error));
        assert!(!is_not_logged_in(&anyhow::anyhow!("something else")));
    }
}
