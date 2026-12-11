# fagbrev

Read and write your own [Fagbrev.io](https://fagbrev.io) apprenticeship from the
terminal. It is made for AI agents as much as for people: you get text in a
terminal and JSON everywhere else, and nothing on Fagbrev.io changes without
`--confirm`.

## Install

You need Google Chrome.

```bash
# Homebrew
brew install lhagfoss/tap/fagbrev

# macOS (Apple Silicon) and Linux
curl -fsSL https://raw.githubusercontent.com/LHagfoss/fagbrev-cli/main/scripts/install.sh | bash

# Windows
irm https://raw.githubusercontent.com/LHagfoss/fagbrev-cli/main/scripts/install.ps1 | iex

# From source
cargo install --git https://github.com/LHagfoss/fagbrev-cli --locked
```

Then log in once. A browser window opens, you log in, and it closes itself:

```bash
fagbrev login
fagbrev status
```

## Commands

| Command | What it does |
| --- | --- |
| `login`, `logout` | Save or remove your login |
| `status` | Progress, document counts and what is waiting for you |
| `goals [N] [--delmal M]` | The 21 competency goals, or one with its delmål; `--missing` for those without documentation |
| `tasks [N]` | The half-year tasks |
| `docs [ID]` | Your documentation, with `--status`, `--query` and `--page`, or one document |
| `feedback [ID]` | What to correct, or the feedback on one document |
| `conversations`, `training` | Assessment conversations; courses and gatherings |
| `attachments list\|download` | Files on a document, its feedback or a goal |
| `context [--goal N]` | Status, documents and a goal in one read |
| `reuse find\|template` | Earlier text that fits a goal, or a template for one |
| `drafts list\|show\|save\|delete` | Drafts kept on this machine only |
| `write submit\|update\|delete\|request-approval` | Change documentation on Fagbrev.io |
| `completions SHELL` | Tab completion for your shell |
| `inspect [PAGE]` | A page's visible text, for debugging |

`fagbrev COMMAND --help` lists the options. `--json` gives JSON in a terminal
too. Wherever a command takes a document ID, the link to its page works as well.

For tab completion in zsh, put this in `~/.zshrc`, after `compinit`:

```bash
source <(fagbrev completions zsh)
```

## Writing

Everything that changes Fagbrev.io is under `fagbrev write`. Without
`--confirm` it prints a preview and opens no page.

```bash
fagbrev drafts save --goal 12 --title "Logging" --content-file logging.md
fagbrev write submit --draft draft-123            # preview
fagbrev write submit --draft draft-123 --confirm  # creates it
```

`update` and `delete` also need the `updated_at` you last read, so they never
overwrite something newer. `delete` only takes drafts.

## For agents

[`skill/SKILL.md`](skill/SKILL.md) teaches an agent the commands. Copy or link
its folder into your agent's skills as `fagbrev`. Because reads and writes are
separate commands, you can allow `fagbrev` and still be asked about
`fagbrev write`.

Pass `--json` if your agent's shell is a terminal. Failures are one JSON object on stderr, `{"ok": false, "code": ..., "error": ...}`.
The exit code is 1 for a failure, 2 for wrong usage and 3 when you need to log in.

## Coming from the MCP server

v0.2.0 replaces the `fagbrev-mcp` server with this command. Your login and
drafts carry over. Remove the server from your MCP client and the old
`fagbrev-mcp` binary.

## Privacy

The login is a separate Chrome profile in your system's application-data folder.
Passwords, cookies and tokens are never printed, and nothing is sent anywhere
but Fagbrev.io. It only does what you could do on the page yourself.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI runs these on macOS, Linux and Windows. Pushing a `vX.Y.Z` tag that matches
`Cargo.toml` and is on `main` publishes a release. [`AGENTS.md`](AGENTS.md)
explains how it works inside.
