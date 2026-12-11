//! Runs the real binary. No test here may reach a browser or Fagbrev.io:
//! the browser path points nowhere, so an attempt fails loudly.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use serde_json::Value;

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("fagbrev-cli-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn run(&self, args: &[&str], stdin: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_fagbrev"))
            .args(args)
            .env("FAGBREV_DATA_DIR", self.path())
            .env("FAGBREV_BROWSER_EXECUTABLE", "/nonexistent/chrome")
            .env_remove("FAGBREV_CDP_URL")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A command that never reads stdin may be gone already.
        let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
        child.wait_with_output().unwrap()
    }

    fn ok(&self, args: &[&str], stdin: &str) -> Value {
        let output = self.run(args, stdin);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn fails(&self, args: &[&str], stdin: &str) -> Value {
        let output = self.run(args, stdin);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?} wrote to stdout");
        serde_json::from_slice(&output.stderr).unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_write_previews_without_a_browser() {
    let home = Home::new("preview");
    let entry = ["--title", "Logging", "--content-file", "-", "--goal", "3"];
    let cases: [(&[&str], bool); 4] = [
        (&["write", "submit"], true),
        (&["write", "update", "doc1", "--updated-at", "now"], true),
        (&["write", "request-approval", "doc1"], true),
        (&["write", "delete", "doc1", "--updated-at", "now"], false),
    ];
    for (command, with_entry) in cases {
        let mut args = command.to_vec();
        if with_entry {
            args.extend(entry);
        }
        let result = home.ok(&args, "What I did.");
        assert_eq!(result["outcome"], "confirmation_required", "{args:?}");
        assert_eq!(result["mutated"], false, "{args:?}");
    }
    assert!(!home.path().join("browser-profile").exists());
}

#[test]
fn a_draft_round_trips_into_a_submit_preview() {
    let home = Home::new("draft");
    let save = [
        "drafts",
        "save",
        "--title",
        "Logging",
        "--goal",
        "3",
        "--content-file",
        "-",
    ];
    let created = home.ok(&save, "First");
    let id = created["draft"]["draft_id"].as_str().unwrap();
    assert_eq!(created["outcome"], "created");

    let mut replace = save.to_vec();
    replace.extend(["--id", id, "--version", "1"]);
    let updated = home.ok(&replace, "Second");
    assert_eq!(updated["draft"]["version"], 2);
    // The version is stale now, so this must not overwrite "Second".
    home.fails(&replace, "Third");

    let preview = home.ok(&["write", "submit", "--draft", id], "");
    assert_eq!(preview["preview"]["content"], "Second");
    assert_eq!(preview["preview"]["target"]["competency_goal"]["number"], 3);

    home.ok(&["drafts", "delete", id], "");
    home.fails(&["drafts", "show", id], "");
}

#[test]
fn bad_entries_are_refused_before_any_browser() {
    let home = Home::new("refuse");
    for (args, stdin, reason) in [
        (
            vec![
                "write",
                "submit",
                "--title",
                "T",
                "--content-file",
                "-",
                "--goal",
                "1",
                "--confirm",
            ],
            "  ",
            "text is empty",
        ),
        (
            vec![
                "write",
                "submit",
                "--title",
                "T",
                "--content-file",
                "-",
                "--confirm",
            ],
            "text",
            "--goal",
        ),
        (vec!["logout"], "", ""),
    ] {
        if args == ["logout"] {
            std::fs::create_dir_all(home.path().join("browser-profile")).unwrap();
        }
        let error = home.fails(&args, stdin);
        assert_eq!(error["ok"], false);
        let text = error["error"].as_str().unwrap();
        assert!(text.contains(reason), "{args:?}: {text}");
    }
    assert!(home.path().join("browser-profile").exists());
}

#[test]
fn a_missing_browser_is_a_json_error() {
    let home = Home::new("browser");
    let error = home.fails(&["status"], "");
    assert_eq!(error["code"], "failed");
}

#[test]
fn wrong_usage_exits_with_2() {
    let home = Home::new("usage");
    assert_eq!(home.run(&["goals", "22"], "").status.code(), Some(2));
    let bad_id = ["write", "delete", "../x", "--updated-at", "now"];
    assert_eq!(home.run(&bad_id, "").status.code(), Some(2));
    let version = home.run(&["--version"], "");
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim(),
        concat!("fagbrev ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn piped_output_is_json_and_completions_are_a_script() {
    let home = Home::new("output");
    assert_eq!(
        home.ok(&["drafts", "list"], ""),
        home.ok(&["drafts", "list", "--json"], "")
    );
    let script = home.run(&["completions", "zsh"], "");
    assert!(script.status.success());
    assert!(String::from_utf8_lossy(&script.stdout).starts_with("#compdef fagbrev"));
}
