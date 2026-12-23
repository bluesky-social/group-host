# The stable toolchain's own binaries first: cargo finds its clippy and
# rustfmt on the PATH, where another install's (Homebrew's) can come first
# and lint with an older clippy than the check workflow's.
toolchain := `dirname "$(rustup which --toolchain stable cargo)"`
cargo := "env PATH='" + toolchain + ":" + env_var('PATH') + "' rustup run stable cargo"
# Left out of the coverage gate: the tests, the harness, and the code made
# from the lexicons (docs/development.md, The lexicons' code).
ignore := "(tests/|harness/|crates/group-host/src/schema/)"
# oxfmt, from the console's packages, and what it formats.
oxfmt := "web/node_modules/.bin/oxfmt"
js := "web harness docs-site examples"

# Install the web pages' packages, the harness's, coverage tools, and
# cargo-deny for `just lint`.
setup: _harness
    cd web && npm install --no-audit --no-fund
    rustup component add llvm-tools-preview --toolchain stable
    command -v cargo-llvm-cov >/dev/null || cargo install cargo-llvm-cov
    command -v cargo-deny >/dev/null || cargo install --locked cargo-deny

# The packages the tests run on Node (the reference PDS they reach the
# network through, and atproto's reader of spaces), installed where they
# are missing or their lockfile has changed since, as it does under a
# checkout that pulls main.
_harness:
    @for p in harness harness/space-reader; do \
      [ "$p/node_modules/.package-lock.json" -nt "$p/package-lock.json" ] || \
        (cd "$p" && npm ci --no-audit --no-fund) || exit 1; \
    done

test: _harness
    {{cargo}} test --workspace

# Tests while working: only those `args` pick, as cargo test takes them.
t *args: _harness
    {{cargo}} test {{args}}

# Fails under 100% of lines or functions, as the test check does.
cov: _harness
    {{cargo}} llvm-cov --workspace --ignore-filename-regex '{{ignore}}' --fail-under-lines 100 --fail-under-functions 100 --show-missing-lines

cov-html: _harness
    {{cargo}} llvm-cov --workspace --ignore-filename-regex '{{ignore}}' --html --open

# The lexicons: goat's lint (github.com/bluesky-social/goat), what it does
# not see, and that they only grow from main's.
lex:
    node harness/lexicons.mjs

# The Rust the lexicons make, written again into crates/group-host/src/schema
# as lexicons.build.json says, and lexicons/upstream pinned in lexicons.json:
# the test that checks them (tests/codegen.rs), told to write them first.
codegen:
    GROUP_HOST_LEX_BUILD=1 {{cargo}} test -p group-host --test codegen

# The docs' links and anchors, as the docs check runs it.
docs:
    node harness/docs.mjs

# The README's diagrams, drawn again into docs/diagrams (harness/diagrams.mjs).
diagrams:
    node harness/diagrams.mjs

# The docs as their site, at http://localhost:4321/group-host/, redrawn as they change.
docs-site:
    cd docs-site && npm ci --no-audit --no-fund && npm run dev

# Cuts the next release from main's change files as the `Release
# <version>` pull (deploy/release.sh), as whoever `gh` is signed in as,
# as the release-pull workflow does on each push to main; --dry-run
# pushes nothing.
release *args:
    deploy/release.sh {{args}}

lint:
    {{cargo}} fmt --all --check
    {{oxfmt}} --check {{js}}
    {{cargo}} clippy --workspace --all-targets -- -D warnings
    {{cargo}} deny check
    node harness/layers.mjs
    node harness/dialogs.mjs
    node harness/strings.mjs
    cd web && npm run check
    for d in examples/*/; do (cd "$d" && npm run check) || exit 1; done

# Formats the Rust (rustfmt) and the console's, the harness's, the docs
# site's and the examples' code (oxfmt, by .oxfmtrc.json), as `lint` and
# the checks expect.
fmt:
    {{cargo}} fmt --all
    {{oxfmt}} {{js}}

# The host, on PORT (2600 by default): docs/reference/config.md.
serve *args:
    {{cargo}} run -p group-host -- {{args}}

# The console, built into web/build, its types from the lexicons.
web:
    cd web && npm run build

# The console, redrawn as its source changes, asking a `just serve` on its
# default port.
web-dev:
    cd web && npm run dev

# The console to use yourself, over a world of its own (harness/dev.mjs):
# the reference PDS with alice, bob and harbor, the host, and the console
# at https://group-host.localtest.me, behind portless, redrawn as its
# source changes; Riders, alice's, and Hikers, bob's, inviting her. Empty
# each time; the host and the command are built again first.
dev:
    cd web && npm run lex
    {{cargo}} build -p group-host -p atgrp
    node harness/dev.mjs

# The console used as people use it (harness/e2e/flows.spec.mjs): in
# Chromium, signed in to through the reference PDS's own approval page,
# and an app signed in as a group through it, over a world of its own.
e2e *args: web
    {{cargo}} build -p group-host
    cd harness && npx playwright test -c e2e/playwright.config.mjs {{args}}

# The guides' pictures, drawn again from the look line above each
# (harness/shots.mjs), each guide over a fresh world of its own: the
# guides named, or all of them. No `look-up` may be running.
[positional-arguments]
shots *guides:
    {{cargo}} build -p group-host -p atgrp
    cd web && npm run lex
    node harness/shots.mjs "$@"

# The console's pages as pictures in target/look, to open: any path, in
# any state, signed in as anyone, on a phone or a desktop, light or dark,
# a dialog open (harness/look/look.mjs, whose top says every option):
# `just look /g/riders.groups.test --as alice`, `just look / --seed full
# --as bob --click 'button[popovertarget=invite]'`. Drawn over a world of
# its own, the console from its source as it is now, or over the one
# `look-up` keeps.
[positional-arguments]
look *args:
    {{cargo}} build -p group-host -p atgrp
    cd web && npm run lex
    node harness/look/look.mjs "$@"

# A world for `just look` to draw over, kept up until ctrl-c: each look
# then takes seconds, not the half minute starting one does. `just look-up
# --invites` keeps one whose host asks for an invite code, for looks given
# --invites.
[positional-arguments]
look-up *args:
    {{cargo}} build -p group-host -p atgrp
    cd web && npm run lex
    node harness/look/look.mjs --up "$@"

# A pull's pictures: a page as main's console draws it and as this
# checkout's does, put on GitHub beside the branch, and the Markdown that
# shows them, to paste in the pull's body (harness/pictures.mjs). It takes
# what `look` takes: `just pictures /g/riders.groups.test --as alice`; and
# `--new`, for what main has no page or button for.
[positional-arguments]
pictures *args:
    {{cargo}} build -p group-host -p atgrp
    cd web && npm run lex
    node harness/pictures.mjs "$@"

# The atgrp command.
atgrp *args:
    {{cargo}} run -q -p atgrp -- {{args}}
