# Working on group-host

For every agent working here: CLAUDE.md is this file, imported.

This is a group host for atproto, built in Rust and Svelte,
implementing the Atmosphere Groups spec
(https://tangled.org/atmospheregroups.org/spec). `docs/design/README.md`
says what is here, what is still to come, and in what order.

Use `rustup run stable cargo` (the Justfile's `cargo`), not a system cargo.
Node is the version `.node-version` names, CI's.

## Running tests

Build and test in CI where you can: open the pull early, push to its
branch as you go, and read what its checks say with `gh pr checks
<number> --watch`, and a failed job's log with `gh run view <run>
--log-failed`.
`just fmt` (rustfmt, and oxfmt for the console, the harness and the docs
site) costs nothing, so run it before pushing; Claude Code runs it on
each file it writes (`.claude/settings.json`).

Build here for a loop CI is too slow for, such as one test being
fixed, with `CARGO_BUILD_JOBS=2`: other agents build on this machine too.

- `just t <cargo test args>` runs a selection; `just cov` the whole gate.
- A test that starts a binary (the host, the command) stops it with
  SIGTERM and waits, never kills it: a killed process writes no coverage,
  and its lines count as never run. The host stops gracefully for this,
  as it does for a deploy.
- `cargo fmt` can put a `?` on a line of its own, which coverage then
  counts as a line never run: bind the value first, or use a named
  function, rather than lowering the gate. A call taking a closure ends in
  `})?;`, the same line.
- An `if` or `if let` with no `else` counts its closing `}` as the path
  where it does not hold: a test takes that path too, or the branch goes
  if it cannot happen. CI's Linux toolchain counts it; this Mac's does not,
  so a line the Mac shows run can still fail the gate.
- A function built more than once (a crate's unit tests build it again,
  and each generic copy is its own) is counted by the most lines any one
  build of it covers: each line must be run in one build, not across
  them. The report then counts such a line without naming it, and
  `--show-missing-lines` and the HTML show nothing missed; `cargo llvm-cov
  report --json` lists each build's counts.

## Building a part

Each pull brings one part of the host, whole: its methods, its records,
its tests, and its page in `docs/`. The tests say what the part must get
right, and come before the code they test.

- The atproto primitives (DRISL, CIDs, keys, the MST, CAR, PLC, service
  auth) are the `atproto` crate, published to its own Cargo registry,
  which `.cargo/config.toml` names. A primitive the host needs goes there,
  as a new version of that crate, checked against atproto's interop test
  vectors and the reference implementation; then this workspace moves to
  that version.
- What a PDS, the OAuth provider and the space alpha do is written here
  as far as the host uses it, and no further.

## Layout

- `crates/group-host`: the server (axum, SQLite through rusqlite). It is
  the PDS for its groups, the authority for their spaces, their OAuth
  server, and answers the `org.atgrp.*` methods. It serves the
  console's pages' queries as XRPC, each with its lexicon under
  `lexicons/`.
- `crates/group-host-mcp`: the MCP protocol and tools, the core's
  methods asked as the member who connected an MCP client; the host serves
  them at `/mcp`.
- `crates/atgrp`: a client for group hosts, and the `atgrp`
  command (creating, inspecting and running groups; seeding; moving a group
  or a host), as `packages/cli` and the host's scripts were.
- `web/`: the console, a SvelteKit app. Its TypeScript types are made from
  the lexicons by @atproto/lex (`npm run lex`, which `dev`, `build` and
  `check` run first) into `web/src/lib/lexicons`, not kept in git.
- `docs-site/`: the docs as a site, made from `docs/` as it is, and
  deployed by the `docs` check on each push to `main`
  (`docs/development.md`).
- `harness/`: the checks beside the tests, and the console's flows end to
  end (`harness/e2e`).
- `examples/`: apps that use a group host as any app would, on atproto's
  own packages; `read-a-group` signs in as a group and reads it, and
  `join-a-group` joins one for a person, at their own PDS.

## Commands and tools

A command is `atgrp <group> <action> <group> ...`: the group a
singular noun for what it acts on (`group`, `role`, `member`, `invite`,
`mod`), then the action, then the group it acts in, then the arguments
it takes in order, then flags. An opposite is `--undo` on the action
(`invite send --undo`), never an `un-` command. `atgrp --help`
lists them by group.

A command and its MCP tool land together, in one pull, from one entry in
`TOOLS` in `crates/group-host-mcp/src/lib.rs`. The tool is
`<group>_<action>`, and takes what the command takes but the group: its
arguments named as the usage names them, its flags in snake case
(`--display-name`, `display_name`; `--undo`, `undo`). The command reads
its words by the tool's schema, and both carry out the same `Plan`, so a
new one is an entry there, its line in the usage, and its row in
`docs/reference/cli.md` and `docs/reference/mcp.md`, each laid out by
group. One action is one tool: a tool that would fold several commands
is split. The commands that make, move or delete a group or an
account (`group create`, `group seed`, `group move`, `group delete`,
`account import`) have no tool, as an MCP client acts in the one group
it was connected to, and should never end it; nor have the `admin`
commands, which read the whole host for its operators. The
host's own command, `group-host move-host`, stands alone.

## The console

- Before changing anything under `web/`, load the `ui` skill
  (`.claude/skills/ui`): its house rules, and `just look`, which draws
  any page in any state as pictures to open (signed in as anyone, a
  group with nothing in it or everything, a dialog open, on a phone, in
  the dark). Look at every state you touch before pushing.
- A pull that changes `web/src` shows each state it changes, before and
  after, in its body: `just pictures` takes what `just look` takes, and
  prints them to paste. One that changes nothing seen says there, on a
  line of its own, `Pictures: none`. The `check` check fails one with
  neither; after editing the body, run it again with `gh run rerun <run>
  --failed`.
- The look is the console's own, all of it in `web/src/app.css` over the
  tokens: warm paper, sections as cards (`Section.svelte`), one colour
  that acts (`--primary`), and rounded headings. A page takes the look
  from the shared rules, never from styles of its own: a new kind of
  thing on a page gets a rule there, written for every page that shows
  it. A button that undoes, removes or turns down is `class="quiet"`.
- The components in `web/src/lib` are layered, atomic design's way:
  `atoms` (one element: an avatar), `molecules` (a few atoms that mean
  something together: a group's row), `organisms` (a part of a page: a
  list of groups), `templates` (a page's layout, without its data). A
  component uses its own layer and those below it, never one above;
  `node harness/layers.mjs` checks it. Pages under `web/src/routes` fill a
  template with what the queries answer, through `#lib/data.ts`.
- The styles are `web/src/app.css`, and every colour, size, space, radius
  and weight in it is a token from `web/src/tokens.css`: take one by name
  rather than writing a value, and add one there when none fits. A colour
  for what it means is its role (`--danger`, `--success`, `--attention`,
  `--done`, `--neutral`), never the hue under it.
- In Svelte markup, keep a run of inline text one expression or one line.
- An act on a page is sent in place (`use:enhance` with `#lib/forms.ts`),
  never a plain post that reloads it at its top; the ui skill says how.
- A dialog's title is fixed words ("Remove this member?"), never a name,
  handle or anything typed, which can be any length; the body says which
  thing. `node harness/dialogs.mjs` checks it.
- Every word a page shows is a message in `web/messages/en.json`, said
  as `m.<key>()` from `#lib/paraglide/messages.js` (Paraglide, which
  `npm run i18n` compiles), so another language is another file there;
  `node harness/strings.mjs` finds words written into markup. A sentence
  with a component in it is one message with markup, drawn by
  `ParaglideMessage`. A refusal from the host is said by its error's name
  (`#lib/errors.ts`), not by the host's English `message`, but for the
  few names it gives several reasons for (`REASONED` there); dates, lists
  and names follow the reader's language (`#lib/locale.ts`).
- Sentence case everywhere; an empty list says what is empty in the
  reader's terms, and the way out (`Empty.svelte`).

## Lexicons

The schemas under `lexicons/` are this host's to change until they are
published from here. Until then, `just lex` lets a schema, def or field
go when nothing here refers to it; `PUBLISHED` in `harness/lexicons.mjs`
turns that off once the first is published.
Once one is published, it is evolved, never changed, with new fields
optional and nothing removed, renamed, retyped, made required or narrowed.
A method's lexicon lists in `errors` each error it answers by name beyond
those any method may (`docs/reference/api.md` lists them), each with a
description of when: a client is to tell one refusal from another by its
name, never by its message. An error the host cannot reach from that
method is not listed.

Every schema of ours (`org.atgrp.*`) follows the Lexicon Style Guide
(https://atproto.com/guides/lexinomicon) and passes `just lex`: goat's
linter, then `harness/lexicons.mjs` for what it does not see (`knownValues`
rather than `enum`; arrays of objects, which can grow, not bare values,
with the small shared ones in `org.atgrp.defs`; a description on
every `main`; a `maxLength` on strings people write; accounts by DID, a
handle only as an account's own `handle`), and that every schema only
grows from main's. Nothing is let off but what the space alpha brings and
goat does not know yet: the `space-ref` format and permissions over a
`space`. The schemas under `lexicons/upstream` are others', copied as
they are for what ours refer to.

## Docs

`docs/` is a small wiki: design pages explain why, the guides show how,
the reference lists what. A change that alters what a page says updates
that page in the same pull:

- what is built and what is next: `docs/design/README.md`
- an environment variable: `docs/reference/config.md`
- an XRPC method or route: `docs/reference/api.md`; an MCP tool:
  `docs/reference/mcp.md`
- a new page: the sidebar in `docs-site/astro.config.mjs`
- a command of `atgrp`, or a `just` recipe: `docs/reference/cli.md`
- building, testing, the checks, releasing: `docs/development.md`
- a flow in the console a guide shows: that guide, its pictures drawn
  again with `just shots` (the `e2e` check fails until they are)

A design page arrives with its part, written from the code here, and
says what this host does, never what another does or where an idea came
from. The `docs` skill (`.claude/skills/docs`) is how a page is written
or checked: facts from the code first, then the page fresh. A guide is
written by the `guides` skill (`.claude/skills/guides`) the same way,
its facts from walking the console with `just look`, its pictures drawn
by `just shots` from the line above each.

## What CI checks

The workflows in `.github/workflows/` run on pushes to `main` and on
pulls into it or into a `feature/` branch:

- `check`: `cargo fmt --check`, clippy with warnings denied, and
  `cargo deny check` (`deny.toml`): no RustSec advisory, unmaintained,
  unsound or yanked crate, permissive licences only, and crates from
  crates.io and the atproto registry alone. No crate has unsafe code:
  `Cargo.toml` forbids it in every target, and the build refuses any.
  On a pull, that a change people see comes with a change file
  (`harness/changes.sh`, Versioning below), and that a change to
  `web/src` comes with pictures (`harness/pictured.sh`, The console
  above).
- `test`: every test, under the 100% gate of lines and functions.
- `web`: oxfmt's format, the component layers, dialogs' titles, words
  as messages, svelte-check (failing on any warning), the build, and
  that each app under `examples/` still types against the lexicons.
- `lexicons`: `just lex`.
- `e2e`: `just e2e`, the console in Chromium over the reference PDS,
  then `just shots --check`: each guide's pictures drawn again, failing
  when what one shows has changed.
- `docs`: `just docs`, every link and anchor landing, and the docs site's
  build; on a push to `main`, the site deployed to GitHub Pages.

Two more release. `release-pull`: each push to `main` keeps the `Release
<version>` pull up to date (`deploy/release.sh`). `release`: once that
pull lands and its commit's checks pass, the version's image is pushed to
ghcr.io/bluesky-social/group-host, and the GitHub release made, which tags
it (`docs/development.md`, The image). On a pull that changes the
`Dockerfile`, it builds the image and publishes nothing.

On a pull, `web`, `lexicons`, `e2e` and `docs` run only when it changes
what they read; otherwise the pull does not list them.

Beside the checks, Claude reviews each pull that is not a draft, a bot's
or from a fork, at each push (`claude-review`), by what
`.github/claude-review-prompt.md` says, and answers a comment that says
`@claude` (`claude-mention`). It approves nothing. Settle what it finds
before merging: fix it, or answer why not.

## Versioning

A pull that changes what someone running a group, calling the host or
using the command or the console sees adds a change file under
`.changeset/`, as `knope document-change` writes one
(https://knope.tech): `default: patch`, `minor` or `major` in its front
matter, then a heading and a line for them. The `release-pull`
workflow turns them into the version and CHANGELOG.md with `knope
release`, in the `Release <version>` pull, on each push to `main`;
merging it releases, and `release` tags it `v<version>`.
Commit titles stay prose: no conventional commits. The `check` check
fails a pull that changes `crates/*/src`, `web/src`, `web/messages` or
`lexicons/org` and adds no change file, unless the pull's body says, on
a line of its own, `Changeset: none`: for a change no one running or
using the host sees. It reads the body as it runs, so after editing the
body, run it again with `gh run rerun <run> --failed`.

## Landing a change

Open a pull rather than committing to `main`: push the work to a branch
named for it (`atproto/mst`, `host/groups`), then

```sh
gh pr create --title "<title>" --body-file body.md
```

the title and body written from `.github/pull_request_template.md`. Commit
titles stay prose, no conventional commits. Once its checks pass, `gh pr
merge <number> --squash` squashes it onto `main`. A pull that conflicts
with `main` runs no checks: merge `main` into it.

Work that should not reach `main` yet goes on a `feature/<name>` branch,
its parts pulls into it.
