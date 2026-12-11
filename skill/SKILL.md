---
name: fagbrev
description: Read and write the user's Fagbrev.io apprenticeship (competency goals, delmål, half-year tasks, documentation, feedback, assessment conversations, training days) with the fagbrev CLI. Use when the user asks about their apprenticeship, læretid, kompetansemål, dokumentasjon, vurderingssamtale or feedback, or wants to write or send in documentation.
---

# fagbrev

`fagbrev` (https://github.com/LHagfoss/fagbrev-cli) reads Fagbrev.io through
a hidden Chrome with the user's saved login. It prints JSON (add `--json` if you
get text instead) and takes 2-10 seconds per read. `--help` on any command lists its flags. Run one at a time: they wait for each other.

Errors are `{"ok": false, "code", "error"}` on stderr. On `not_logged_in`
(exit code 3), ask the user to run `fagbrev login` and log in themselves.

## Changing things

Everything that changes Fagbrev.io is under `fagbrev write` and only previews
until `--confirm`. Show the user the preview, and add `--confirm` only after
they approve it. Never retry a failed confirmed write before looking the
document up: it may have been saved.

1. `fagbrev drafts save --goal 12 --title "..." --content-file -` with the text
   on stdin keeps it on this machine.
2. `fagbrev write submit --draft ID` previews; with `--confirm` it is created.
3. `fagbrev write request-approval DOC --draft ID` sends it in, if the saved
   document still holds exactly the draft.

`write update` and `write delete` need `--updated-at`, copied exactly from
`fagbrev docs ID`. Writing to a delmål is not supported, only to a goal.

Write in the user's own words from what they tell you they did; never invent
work, results or dates. Titles and text are Norwegian unless they say otherwise.

## Which command answers what

- How am I doing, what is waiting for me: `fagbrev status`.
- What must I fix: `fagbrev feedback`. One document's feedback:
  `fagbrev feedback ID`.
- What have I written: `fagbrev docs [--query TEXT]`; one with its text:
  `fagbrev docs ID`.
- What does a goal ask for: `fagbrev goals 12`. Which goals lack documentation:
  `fagbrev goals --missing`; which delmål: `fagbrev goals --all-delmal --missing`.
- Half-year tasks: `fagbrev tasks`.
- Next assessment conversation: `fagbrev conversations`.
- Courses and gatherings: `fagbrev training`.
- Files: `fagbrev attachments list --doc ID`, then
  `fagbrev attachments download --doc ID --number 1 --output FILE`.
- Background before writing about a goal: `fagbrev context --goal 12`, and
  `fagbrev reuse find --goal 12` for earlier text that fits (reads every document,
  about a minute).
