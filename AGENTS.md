# fagbrev technical notes

How the CLI works inside. The README covers using it.

## Layout

- `src/main.rs`: logging, exit codes, and always closing Chrome.
- `src/cli.rs`: the arguments (clap). `src/commands.rs`: what each command does.
- `src/session.rs`: the Chrome process, waiting for pages, the login check.
- `src/browser.rs`: everything that knows what Fagbrev.io looks like.
- `src/context.rs`, `src/reuse.rs`, `src/drafts.rs`, `src/attachments.rs`: logic
  that mostly needs no browser. `src/data.rs`: the JSON types.
- `src/text.rs`: what a person at a terminal sees instead of JSON.
- `tests/cli.rs`: runs the binary with no usable browser.

Stdout carries only the result: text in a terminal, JSON otherwise or with
`--json`. Logs and errors go to stderr.

## The browser

`chromiumoxide` drives headless Chrome on a saved profile. A command launches
Chrome once, on its first `open_page`, and `main` closes it through
`session::shutdown()` on every way out, Ctrl-C included. Only one process can
use a profile, so a lock file makes parallel commands wait for each other.

There is no daemon: a read takes 2-6 seconds, most of it the site itself.

Environment, for development and tests: `FAGBREV_DATA_DIR`,
`FAGBREV_BROWSER_EXECUTABLE`, and `FAGBREV_CDP_URL` to attach to a running
Chrome. The data folder is still called `fagbrev-mcp`, since existing logins
and drafts are in it.

## Reading pages

- Only the visible pages are read. Never call Firebase or the site's own
  endpoints, and never invent an ID. Delmål, attachments and feedback have
  no IDs; their numbers are positions on the page.
- **The site paints zeros and empty lists before its data arrives.** Never trust
  the first value: use `wait_for_stable` and ask for longer when the value looks
  like a placeholder. A silent wrong answer is worse than a slow one.
- Wait for conditions with `wait_for`, not fixed sleeps. It also notices the
  login form and fails with `NotLoggedIn`. On timeout, fail and name what was
  missing; never return an empty result instead.
- Pages are laid out for the window size. Headless Chrome must not fall back to
  an emulated 800x600, where the dashboard drops whole lists.
- The documentation table remembers its last search in localStorage, so list
  reads always pass `size`, `p` and `q` (empty clears it). `status` filters.
- Delmål come from the expanded goal's `Delmål ( N )` list, not from the
  description, which has a similar list of suggestions.
- Opening one goal on the plan page closes the others. `innerText` skips hidden
  text, so reads across several goals use `textContent`.
- An attachment opens in a viewer; its "Last ned" button saves the file.
- JavaScript in raw strings (`r#"..."#`) takes single backslashes: a doubled
  `\\s` silently matches nothing. A test scans `src/browser.rs` for it.

## Writing

- Every write needs `--confirm`. Without it the command checks its input and
  prints a preview, with no browser.
- **Opening the new-documentation form creates a blank draft on the site.** It is
  a write. Any failure after that must name the draft's ID.
- Update and delete need the exact `updated_at` from an earlier read; delete only
  takes drafts. Approved documentation is left alone.
- A write counts as done only after a fresh page shows it. Otherwise report
  `unconfirmed`, or an error that says to look the document up first.
- Delmål targets are refused, since their selection cannot be verified.
- Never click "Start samtalen" or "Start forberedelsen" under conversations.

Drafts are local JSON files and reach Fagbrev.io only through `fagbrev write`.
Attachments are at most 25 MiB and replace a file only with `--overwrite`.

## Checks

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Test parsers with made-up data: this repository is public, so no names, IDs or
text from a real account. Live checks are read-only, on existing pages.

When a command or option changes, update `README.md` and `skill/SKILL.md`.

## Releasing

Bump `version` in `Cargo.toml`, merge, then push a matching `vX.Y.Z` tag on
`main`. `.github/workflows/ci.yml` builds, tests the installers and publishes.
