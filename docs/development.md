# Development

The minimum supported Rust compiler is 1.98. CI and release builds use the exact version in `rust-toolchain.toml`. Linked runner networking requires a newer compiler than the previous 1.89 floor; keep the declared floor aligned with the versions we test.

This page is the maintainer's reference: how the tests, fuzzers, CI and releases work, and how the screenshots and the site are made. [CONTRIBUTING.md](../CONTRIBUTING.md) covers building twr, the checks a change must pass and how to send one.

## Tests inside a twr thread

The tests run from inside a twr thread too. Their hubs and clients descend from that thread, so they would count as its agent; the CLI tests give their throwaway hubs (under a temporary `TWR_HOME`) and their own clients one token instead, in the file `TWR_TEST_USER_TOKEN_FILE` names, and a debug build of twr, which is what the tests run, takes a client that presents it for the user when its hub was started with it under `TWR_HOME`. The hub trusts the file only when it's a regular file (not a link) owned by the hub's user with no group or other access, and only debug-build clients send it. A hub without `TWR_HOME`, or started without the variable, ignores the token, and so does every release build, the one you install: anyone can write a token file, so it never makes an agent the user of a real hub. A hub the TUI starts on its own never gets the variable. CI checks that a release build ignores the token ([CI](#ci)). From a thread, a full test run is a good [job](usage.md#jobs): `twr job run --slots 2 -- cargo test --workspace`.

The tests use a scripted fake adapter plus recorded Claude Code, Codex and Grok Build sessions, so they don't need any agent CLI installed or signed in. The recordings live in `crates/twr-adapters/tests/fixtures/`, one JSON line per message in either direction.

## Tests on macOS

The reap, attach and agent tests start `sleep` and `sh` with marker variables and read them back the way twr does on macOS, with `ps -E`. macOS 27 hides the environment of Apple's own programs (`/bin/sleep`, `/bin/sh`, `/bin/zsh`) from every other process, the same user's included, so there those tests skip and say why (`skipping <test>: this machine does not show the environment of ...`). They probe this once per test binary (`twr_runner::reap::test_environs_hidden`). CI sets `TWR_TEST_REQUIRE_PROCESS_ENV=1`, which makes such a skip a failure, so CI runs them on every run. twr itself does not treat such a hidden shell as a possible agent when the process above it shows its environment, lacks the agent marker and is not `twr` (tmux, an editor, the desktop app): `reap::tests::a_users_shell_under_tmux_is_not_an_agent_on_macos` checks this with real processes on such a machine. `reap::tests::this_processs_own_chain_hides_nothing` still skips there when the test run's own chain has such a shell under a `twr`, init or a process that is gone.

Tests that compare paths twr reports resolved with the temporary directories they make resolve those first: macOS's `$TMPDIR` is under `/var`, a link to `/private/var`. CI's macOS job also points `TMPDIR` at a directory with no links in its path.

## Tests keep to temporary directories

A test writes only under directories it made for itself (`tempfile`), never in your own: twr's state, data and config directories (`~/.local/state/twr`, `~/.local/share/twr`, `~/.config/twr`, `~/Library/Application Support/twr*`) belong to the hub and desktop app you run. The code under test gets its directories from the test:

- A hub in a test gets its data directory and config in `HubOptions`, and a CLI test runs `twr` with a temporary `TWR_HOME`, which moves everything of twr's there: config, data, socket, and a `twr runner`'s machine lock (`$TWR_HOME/runner-locks/`).
- The runner library never finds a path in your directories by itself. A box's machine lock is `RunnerOptions::machine_lock`, which `twr runner` sets to the one in your state directory (`twr_runner::client::machine_lock_path`), and which is `None` in the options a test builds, so a test's runner takes no machine lock unless it names one under its own directory (`twr_runner::client::machine_lock_in`). A test checks that options built as tests build them take none. Before this, each run of the runner tests left an empty `gpu-<hash>.lock` in `~/.local/state/twr/runner-locks/`, one per test hub's port.
- Resolving the standard locations from the environment (`twr_core::paths::Paths::from_env`, `machine_lock_path`) is for the binaries; a test passes its own environment to the `_in` / `resolve` variants instead of setting process-wide variables, which would race with the tests running beside it.

To check a change against this, run the whole suite with a throwaway home and look at what appears there:

```sh
mkdir -p /tmp/twr-home-check
CARGO_HOME=$HOME/.cargo RUSTUP_HOME=$HOME/.rustup GIT_CONFIG_GLOBAL=$HOME/.gitconfig HOME=/tmp/twr-home-check \
  cargo test --workspace --locked --no-fail-fast
find /tmp/twr-home-check
```

Nothing of twr's should be there. On macOS the Command Line Tools' `python3`, which some tests run as a fake agent, keeps its own bytecode cache in `~/Library/Caches/com.apple.python`; that is Python's, not twr's.

## Disk usage

Each twr worktree builds into its own `target/`, so several threads working on twr at once can fill a disk. Measured on Linux with Rust 1.98, a full `cargo test --workspace --no-run` followed by one edit-and-rebuild of `twr-hub` (what an agent does all day):

| Dev profile | `target/` | test and bin executables | incremental cache | full build | rebuild after an edit |
|---|---|---|---|---|---|
| full debuginfo (Cargo's default, before) | 15 GB | 9.3 GB | 4.4 GB | 429 s | 58 s |
| `debug = "line-tables-only"` (now) | 7.2 GB | 3.4 GB | 2.9 GB | 434 s | 55 s |
| the same, dependencies without debuginfo | 6.4 GB | 2.9 GB | 2.9 GB | 510 s | 100 s |
| the same, `incremental = false` | 4.3 GB | 3.4 GB | none | 642 s | 171 s |

(Times on a shared 4-core machine under load: compare them, don't quote them.) What takes the space is the 48 executables of a test build, each linked with all of its crates: 39 integration test files, 22 of them in `twr-hub`, link the whole hub into ~250 MB each, three quarters of which was debuginfo. The workspace `Cargo.toml` therefore keeps only line tables in dev and test builds: panics and `RUST_BACKTRACE` still show files and lines. `CARGO_PROFILE_DEV_DEBUG=full` brings full debuginfo back for one build. A `target/` also grows over time, because cargo never removes old artifacts: one worktree reached 19 GB with stale test binaries and incremental sessions. `rm -rf target/debug/incremental` is always safe; `cargo clean` frees all of it.

Building part of the workspace adds copies too. Cargo turns on a dependency's features for what it builds, dev-dependencies included (`twr-hub`'s tests use `rmcp` with `client`), so `cargo test -p twr-hub`, `--test runners` or `--lib` compile `rmcp`, `twr-mcp` and everything above them again, apart from the full build's artifacts. To run a few tests, keep the workspace selection and filter by name: `cargo test --workspace -- <name>`.

twr helps from its side:

- Deleting a thread deletes its build output (`target/` and the rest of `[threads] park_disposable`) instead of keeping it in the trash for a week ([worktrees.md](worktrees.md#delete)), on Linux and macOS. Parking a clean thread already removes it everywhere.
- `[threads] env` and `[projects.<name>] env` set build variables for the agents' processes ([configuration.md](configuration.md)), e.g. `env = { CARGO_INCREMENTAL = "0" }` on a machine short of disk, at the price of the slower rebuilds above.

What doesn't pay off for twr's own threads:

- One `CARGO_TARGET_DIR` for every worktree of the project. Dependencies would be built once, but cargo locks the target directory for each build, so parallel threads wait for each other, and branches with different sources give their workspace crates the same artifact names, so each thread's build overwrites the others' and the next build of the others recompiles them. A thread's `cargo test` could even run binaries another thread just rebuilt. It suits one thread at a time, not parallel work.
- sccache (`RUSTC_WRAPPER=sccache`) shares compiled dependencies between worktrees, but only saves build time: each `target/` still gets its own copies, the cache adds its own, and it doesn't cache incrementally built workspace crates or linked executables, which are most of the size.
- Merging the integration test files of each crate into one test binary (`tests/it/main.rs` with a module per file) would save most of the executables' size and link time, about 1.5 GB per worktree for `twr-hub` alone with line tables. But it means moving every test file, which conflicts with every branch in flight, and tests that run in one process share its state. It's worth doing once few branches are open.

## Timing startup

`TWR_TRACE_STARTUP=<file>` has every twr process that sees the variable append one line per step to the file: `<microseconds since the Unix epoch> <pid> <step>`. Bare `twr` passes it on to the hub it starts, so one file has both sides:

```sh
TWR_TRACE_STARTUP=/tmp/twr-start.log twr
```

The CLI marks loading the config and each probe of the hub socket; the hub, locking its data, binding its socket, opening the store, loading and folding the log, recovering and serving, and how long it took to tell who each connection is; the TUI, connecting, subscribing to the control stream, the `Loading…` frame, the end of the control replay, the transcript's subscription, each key, and each frame that shows another thread or loading state, with how long it took to draw. Without the variable nothing is written. The hub's lines say whether it started from a checkpoint (`hub: checkpoint <id> loaded`, or why one was not used) and how many events it then loaded and folded.

`crates/twr-hub/src/hub/bench.rs` times the hub's start: loading and folding the whole log, then writing a checkpoint and starting from it (one 5 000 events behind the log, and one covering all of it). It makes its log up by default; `TWR_BENCH_DB` names a copy of a real `twr.db` instead (it writes checkpoints into it):

```sh
TWR_BENCH_DB=/path/to/copy/twr.db cargo test --release -p twr-hub --lib -- --ignored --nocapture replay_bench
```

The checkpoint tests (`hub::checkpoint`) start a hub from a checkpoint at every control event of a made-up log and compare its state with a fold of the whole log, byte for byte. `TWR_CHECKPOINT_DB` names a copy of a real log for the same check at a few of its control events (`--ignored checkpoints_of_a_real_log`, in release mode), and `TWR_CHECKPOINT_CHECK=1` makes every hub of the crate's own tests check its log that way as it goes away.

`crates/twr-tui/src/bench.rs` times what the TUI does with a replay: decoding a control stream of about 30 000 items, applying it, decoding and applying the orchestrator's last 2000 events, laying out the conversation and drawing it. It makes its log up by default; `TWR_BENCH_CONTROL` and `TWR_BENCH_TRANSCRIPT` name files of a real hub's stream lines instead (what `control.subscribe` and `thread.subscribe` push):

```sh
cargo test --release -p twr-tui --lib -- --ignored --nocapture replay_bench
```

It also times the same replay compacted as a hub compacts it (`control.subscribe` with `compact`). `compact_tests.rs` checks that a compacted replay leaves the TUI in the state a full one does, on made-up logs, and by hand on a real stream (`TWR_BENCH_CONTROL`, `compacted_real`); `crates/twr-hub/src/hub/bench.rs` `compact_bench` times the hub's selection on a copy of a real `twr.db` (`TWR_BENCH_DB`).

## The fake runtime

The `fake` runtime plays a prompt line by line. Lines that start with a directive do something; other lines become the agent's reply. It's only available with `TWR_ENABLE_FAKE=1`, because `!write` writes files.

| Directive | Effect |
|---|---|
| `!perm <tool> [input]` | a tool call that asks for permission; waits for the answer |
| `!ask <question>\|a\|b` | a question with options `a` and `b`; waits for the answer |
| `!tool <tool> [input]` | a tool call that succeeds |
| `!write <file> [text]` | writes `text` to `file` in the thread's directory |
| `!sleep <ms>` | pause |
| `!think <text>` | a thinking event, when `[threads] thinking` is on |
| `!long <bytes>` | a reply of that many bytes |
| `!error [msg]` | end the turn with an error |
| `!transient [n]` | end the turn with a transient error; the next `n - 1` turns fail too |
| `!giveup` | reply "I couldn't finish" |
| `!crash` | exit with code 1 |

`crates/twr-adapters/src/fake.rs` has the details. Scripted tests can emit `Step::EmitSession` for task lifecycle and autonomous-turn events without a turn stamp. `twr-hub/tests/background.rs` exercises background status, automatic resumption, stalled/lost tracking and exit/replay cleanup through the fake adapter.

## The command fuzz

`crates/twr-decisions/tests/command_fuzz.rs` checks how the hub reads the orchestrator's relayed answers and mode changes (`crates/twr-decisions/src/code/command.rs`) against a reference of the same short-command grammar written independently in the test. The fuzz draws random threads (some named or aliased by a stoplist word, a negative pronoun, a noun, a courtesy or qualifier word or a number, some sharing a name part, some near an orchestrator), waiting items (permissions, deny-only permissions, permissions listing no options, questions, an orchestrator's item) and messages: commands built from the grammar, mutations of them (a second sentence, a question mark, courtesy, a label, a typo of a name, a word outside the grammar, a joiner or a mark swapped) and random tokens. Mode calls are sometimes written otherwise ("p'lan", "PLAN", "pl-an") and canonicalized as the hub does for a generic ACP agent. It checks that every call's verdict (direct, uncovered, conflict) equals the reference's, so a message outside the grammar is never direct; that a question is never answered directly; that in a model of the hub nothing is applied without a covering command or the user's Confirm; and that the confirm card for the proposals, with names, labels and summaries now and then full of escapes, invisible characters and the card's own syntax, shows no invisible character as is and reads back as exactly its actions. The regular test run does 10k seeded cases. Before a release, and after any change to the command reading, run 1M cases in release mode, in a target directory of its own that you delete afterwards:

```sh
CARGO_TARGET_DIR=target/fuzz cargo test --release -p twr-decisions --test command_fuzz -- --ignored --nocapture
rm -rf target/fuzz
```

`TWR_FUZZ_SEED` and `TWR_FUZZ_CASES` change the seed and the number of cases; a failure prints the seed, the case and the message.

`crates/twr-decisions/tests/command_bounds.rs` reads messages of the hub's largest size (256 KiB) and messages at the grammar's caps, against items with very long labels, and checks with a counting allocator that each is read quickly and with little memory. The hub reads the message under its core lock, so this guards the caps: 4096 bytes and 48 tokens per message, checked before anything is parsed, and 8 clauses per message and 16 groups per target list, which bound each reading (a longer target list is dropped as a reading; the shorter readings stay). Option labels are never read as words, so a long label costs nothing.

## The translator fuzz

`crates/twr-adapters/tests/translate_fuzz.rs` checks the approval cards of the Claude Code, Codex and ACP translators, which decide what a permission item shows. Each case replays a recorded fixture (Grok Build's for ACP, plus a scripted session for the standard dialect) with its approval requests rewritten and repeated, under the same id and under new ones, and the other lines now and then damaged: a JSON value replaced, a key dropped or added, bytes flipped, the line cut short, dropped or sent twice. Commands, titles and grant roots mix printable ASCII, spaces at the ends, newlines, tabs, other control characters, bidirectional controls and zero-width characters, non-ASCII whitespace, combining marks, non-ASCII letters and the card's own marks, at lengths around each cut. Codex commands come wrapped in `bash -lc` or `sh -c`, quoted either way, nested or broken.

The test decodes the card's escaping with its own reader, written from the rule in `render_command`'s documentation, and reads what runs from the request line the item came from. For every permission item it checks that no translator panics; that the summary, and `full_input` when the summary shows only the start, decode back exactly to the command that runs (a Claude `Bash` request's `command`, followed by every other field of the input but its `description` and `timeout`, the Codex `command` or the script of its shell wrapper as POSIX quoting reads it, an ACP tool call's title or, untitled, its input), and that the labels a runtime supplies (Claude's tool name, an ACP call's kind) show marked; that a command past 64 KiB of marks makes the item deny-only; and that an `allow` answer approves exactly that request, and denies when the item is deny-only. The regular test run does 300 cases per translator. The long run does 100k each, a few minutes in release mode:

```sh
CARGO_TARGET_DIR=target/fuzz cargo test --release -p twr-adapters --test translate_fuzz -- --ignored --nocapture
rm -rf target/fuzz
```

`TWR_FUZZ_SEED` and `TWR_FUZZ_CASES` change the seed and the number of cases, and `TWR_FUZZ_CASE=n` runs case n alone. A failure prints the seed, the case, the request line and the item.

## The frame fuzz

`crates/twr-hub/tests/frame_fuzz.rs` checks how the hub and a runner decode runner protocol messages. Byte streams of WebSocket frames go through tungstenite with the hub's own limits (`pre_auth_ws_config` before a connection authenticates, `runner_ws_config` after): frames at the limit and one byte past it, headers that promise up to 2^63 bytes, fragments that add up past the limit, damaged bytes. Each text message is then decoded as both `RunnerMsg` and `HubMsg`. The messages are valid ones of every kind, mutated ones, random JSON, deep nesting, huge numbers and long escapes. The test checks that nothing panics; that a counting allocator sees decoding take at most 128 times the message's length, and at most 1 MiB for a message of the 8 KiB an unauthenticated peer may send; that tungstenite never yields a message past its limit and refuses a lying header before allocating for it; that every message that decodes encodes back to the same message; and that the handshake accepts a nonce only as 64 lowercase hex digits and a proof only for the same token, side, box and nonces. The regular test run does 4000 cases. The long run does 2M, a few minutes in release mode:

```sh
CARGO_TARGET_DIR=target/fuzz cargo test --release -p twr-hub --test frame_fuzz -- --ignored --nocapture
rm -rf target/fuzz
```

The variables are those of the translator fuzz.

## The runner fuzz harness

`crates/twr-hub/tests/runner_fuzz.rs` is a seeded stress test for the runner reconnect paths. It runs an in-process hub and two real runners behind a relay that cuts connections at any byte, drops and delays messages, makes stale connections, crashes and restarts runners and the hub, and fails SQLite writes. Every few steps it quiesces and checks the invariants: contiguous sequence numbers, replay equal to live state, at most one live runtime per thread, every answer delivered once to the right item, every prompt run once, nothing stuck.

It runs 20 seeds of 40 steps as part of `cargo test`. The long run takes about 30 minutes:

```sh
cargo test -p twr-hub --test runner_fuzz -- --ignored --nocapture
```

| Variable | Effect |
|---|---|
| `TWR_FUZZ_SEED=7` or `7,19` | only these seeds |
| `TWR_FUZZ_SEEDS=n` | number of seeds (default 20; the long run 500) |
| `TWR_FUZZ_BASE=n` | first seed (default 1; the long run 1000) |
| `TWR_FUZZ_ITERS=n` | steps per seed (default 40; the long run 60) |
| `TWR_FUZZ_JOBS=n` | seeds in parallel (default 2) |
| `TWR_FUZZ_MINUTES=n` | the long run starts no new seed after this (default 30) |
| `TWR_FUZZ_TMP=dir` | where the data goes (default `/dev/shm` when there is one) |
| `TWR_FUZZ_LOG=warn\|info\|debug` | tracing to stderr |
| `TWR_FUZZ_TRACE=1` | print the step log as it happens |

A failure prints the seed, the invariant, the details and the end of the step log, and keeps the data directory. A seed fixes the actions but not the thread scheduling, so run a failing seed a few times.

## The container box test

The regular suite tests container boxes through a fake `docker exec`. The tests that use a real docker are ignored; run them where `docker` works for your user:

```sh
cargo test -p twr-cli --test ssh_box container_box -- --ignored
```

They build `docs/tools/container-box/Dockerfile` once as `twr-test-box:<the Dockerfile's hash>` (its base pulled the first time, which needs the network), and run each case in a container of its own, removed at the end: a box from `twr box add --command` to the container's removal (a thread's turns, doctor, `docker restart`, `docker stop` and `start`, the hub's client killed during a daemon restart, `twr hub stop`), the terminal paths (a clone whose client is killed, Ctrl-C during a clone, the detach keys during `twr box login`), and a container that runs as root. The image stays for the next run; `docker image rm twr-test-box:<hash>` removes it. `TWR_TEST_BOX_IMAGE` names another base image (default `ubuntu:24.04`): the debug build the tests upload needs this machine's glibc or newer there.

## The relay's tests

`crates/twr-relay` ([relay-protocol.md](relay-protocol.md), [relay.md](relay.md)) has five kinds of test. The regular suite runs the first three:

- `tests/conformance.rs` runs relays in-process on loopback, with and without a DNS name, and exercises each section of the protocol through `twr_relay::client` and raw frames.
- `tests/vectors.rs` checks the code against the frozen version 1 vectors in `tests/vectors/v1.json`. Until version 1 is released, `TWR_RELAY_WRITE_VECTORS=1 cargo test -p twr-relay --test vectors` regenerates them. After that, a change to the file is a protocol change.
- `tests/parse_fuzz.rs` mutates what the relay reads before anything is authenticated: ClientHellos made by rustls, certificates, frames, admission bodies, relay URLs and labels. The regular run does 20k cases. Before a release, and after any change to those parsers, run 2M cases in release mode, in a target directory of its own that you delete afterwards:

  ```sh
  CARGO_TARGET_DIR=target/fuzz cargo test --release -p twr-relay --features server --test parse_fuzz -- --ignored --nocapture
  rm -rf target/fuzz
  ```

  `TWR_FUZZ_SEED` and `TWR_FUZZ_CASES` work as for the other fuzzes.
- `sh docs/tools/relay-acme-pebble.sh` takes the Let's Encrypt path against pebble, Let's Encrypt's ACME test server, in Docker on loopback (the image is pinned by digest). It runs the ignored `tests/acme.rs`: one certificate for the relay's name and its iroh name over tls-alpn-01 on the relay's own port. No real ACME service is contacted.
- `sh docs/tools/relay-compat.sh` builds the last two releases in a temporary worktree and runs this build's relay against their `twr relay probe`, and their relays against this build's probe. Releases from before the relay existed are skipped and named. `RELAY_COMPAT_TAGS` picks other revisions.

## A runner protocol bump

Each runner protocol version has fixtures captured from a real revision of it, in `crates/twr-core/tests/fixtures/runner-protocol-<version>`: what its runner sends, what the hub sends a drained runner as that revision decodes it, and its handshake proofs. `crates/twr-core/tests/runner_protocol_fixtures.rs` checks the tree against them, and `DRAINABLE_PROTOCOLS` lists the older versions the hub drains instead of refusing ([runners.md](runners.md#a-new-twr-build)). When you bump `PROTOCOL_VERSION`:

1. In the working tree that bumps it, capture the new version's fixtures. The fixture test needs them before the bump can pass, so they come from the tree, not from a commit:

   ```sh
   docs/tools/capture-runner-fixtures.sh --worktree <new version>
   ```

   It takes the tree's tracked files, changes included (`git add` a new file first), builds the capture there in a temporary worktree under `target/`, and writes the three files. They name `HEAD` as their revision, with `"uncommitted": true` when the tree had changes.
2. Run `cargo test -p twr-core --test runner_protocol_fixtures`. When an outbound value changed since the previous version's fixtures were captured, capture its `hub-accepts.json` again from the last commit that spoke it: `docs/tools/capture-runner-fixtures.sh <that commit> <previous version>`.
3. Keep the previous version in `DRAINABLE_PROTOCOLS` only if its fixtures pass and the bump changed nothing a drain uses (the `PROTOCOL_VERSION` and `DRAINABLE_PROTOCOLS` docs in `twr_core::runner` say what that is). Otherwise leave it out: the hub then replaces such a daemon at once, its agents recorded as stopped for the upgrade.

## CI

`.github/workflows/ci.yml` runs on every push to `dev` and `main` and on every pull request. It uses `pull_request`, never `pull_request_target`, so code from a fork runs without the repository's secrets and with a read-only token, and GitHub asks a maintainer to approve the workflows of a first-time contributor before they run. A new push to a pull request cancels the run still going for its previous one. On `dev` and `main` a new run waits for the one in progress instead, and GitHub keeps one waiting run per branch: a newer push replaces the run still waiting, so of quick pushes only the first and the last get a CI result. The jobs:

- `cargo fmt --check`, shellcheck over `install.sh` and the shell scripts in `docs/tools/` and `.github/scripts/`, and the docs' relative links (`docs/tools/check-links.py`);
- clippy with `-D warnings` and `cargo test --workspace --locked` on Ubuntu and macOS, with Git LFS installed so the LFS tests of `twr-runner` run;
- the `twr-runner` tests on Linux with `RUSTFLAGS=--cfg twr_ps`;
- both test jobs with `TWR_TEST_REQUIRE_PROCESS_ENV=1`, so the tests that read the environment of processes they start fail instead of skipping ([Tests on macOS](#tests-on-macos));
- `cargo deny check` (cargo-deny 0.20.2), with the rules in `deny.toml`: the licences twr's dependencies may have, no known vulnerability or unmaintained crate (except the advisories `deny.toml` ignores, each with its reason), crates from crates.io only, no OpenSSL, and HTTP only in the crates `deny.toml` names (the updater, the gateway, link discovery and the relay). A dependency with a new licence fails it until the licence is added to both `deny.toml` and `about.toml`;
- actionlint (a checksum-pinned release binary) over the workflows, with shellcheck over their `run:` scripts;
- the desktop and mobile apps' TypeScript in `clients/`: `npm ci`, `tsc --noEmit`, the vitest suite, `prettier --check` and `npm audit --audit-level=high` over the whole tree (Electron and the Capacitor runtime ship in the apps but are devDependencies), less the advisories `.github/scripts/npm-audit.py` allows, each with its reason: one with no fix yet whose code doesn't ship in the apps. `.github/workflows/desktop.yml` and `mobile.yml` build and test the apps themselves when `clients/` or the crates change: the packaged desktop apps, the iOS app (Debug for its QA, and the Release configuration compiled once) and the Android app (`assembleDebug`, Android lint and its JVM unit tests). Those two are path-filtered and not required checks. From a push to `dev`, a passing Desktop run's packages and the Android job's APK go on the `desktop-dev` and `android-dev` pre-releases ([The latest dev builds](install.md#the-latest-dev-builds)), the desktop ones by `desktop-dev-release.yml`;
- a real-systemd job on Ubuntu: it starts a user manager for the runner's user and runs the ignored `real_systemd_scope` test of `crates/twr-hub/tests/limits.rs`, one worker under `cpu_weight` and `memory_high` whose scope and slice it checks with `systemctl --user show`. When no user manager comes up, it skips with a notice; when one does, the test must not skip (`TWR_TEST_REQUIRE_SYSTEMD`). The rest of the suite replaces `systemd-run` and `systemctl` with stubs. On a machine with a user manager, run it with `cargo test -p twr-hub --test limits -- --ignored real_systemd`; it sets the weight of your `twr.slice` while it runs and puts the old value back;
- the relay's compatibility job (`docs/tools/relay-compat.sh`) and its ACME job against pebble (`docs/tools/relay-acme-pebble.sh`), both on Ubuntu and on loopback ([The relay's tests](#the-relays-tests));
- when run by hand, `gh workflow run ci.yml`, the four release builds, without publishing (each push to `dev` runs the two Linux ones too, and keeps their archives for two weeks as the run's `twr-cli-<target>` artifacts, and its `Publish the dev CLI` job puts them on the `cli-dev` pre-release, for [installing the latest dev build](install.md#linux-cli); not on pull requests, and not a required check): the static musl builds for Linux x86_64 and aarch64 with cargo-zigbuild, and the Apple silicon and Intel builds on the arm64 macOS runner. Each one checks its binary the way a release does and packs the archive, `NOTICE` and `THIRD-PARTY-LICENSES.html` included. The x86_64 Linux build also checks that the release binary ignores the test token: `.github/scripts/test-token-check.py` starts its hub with `TWR_TEST_USER_TOKEN_FILE` and checks that a client under a `TWR_AGENT` marker that presents the token is still an agent and is refused `hub.shutdown`. (The aarch64 build runs under qemu, where the check isn't run; the gate it tests is the same code on every target.) Locally, `python3 .github/scripts/test-token-check.py --twr target/release/twr --expect refuse` checks a release build, and `--twr target/debug/twr --expect accept` shows a debug build taking the token. Run the release builds before tagging; `gh workflow run ci.yml -f release-builds=false` runs only the regular jobs.

Every job uses the Rust version pinned in `rust-toolchain.toml`. The `release-build` job copies its setup, build commands and checks from `release.yml`, so a broken cross build shows up before a tag is pushed. When you change one, change the other.

## Branches

Work lands on `dev` through pull requests. `main` moves through pull requests from `dev` merged with a merge commit: for a release, whose tree is that of the `dev` commit being released, and in between for changes to the site or `install.sh` that should go live before the next release. So `main` can be ahead of the latest release tag; `cargo install --branch main` builds `main`, not necessarily a release. twr.tools deploys from `main` (see [Website](#website)): it serves `main`'s `install.sh`, which installs the latest *release* (or the `TWR_VERSION` you name), never `main`'s code.

## Releases

1. On `dev`, set the version in the workspace `Cargo.toml` (`cargo update -w` updates `Cargo.lock`) and move the changelog's `[Unreleased]` notes under it, through a pull request.
2. The push runs CI. Then run it by hand on that commit, `gh workflow run ci.yml --ref dev`, and wait for it to pass, release builds included (`gh run watch`). Also run the long command fuzz locally, `cargo test --release -p twr-decisions --test command_fuzz -- --ignored --nocapture` (see [The command fuzz](#the-command-fuzz)), and the long [translator](#the-translator-fuzz) and [frame](#the-frame-fuzz) fuzzes.
3. Open a pull request from `dev` to `main` and, once its checks pass, merge it with a merge commit: both branches refuse direct pushes, admins included. Check that the merge commit has the tree of the `dev` commit tested in step 2 (`git diff <that commit> origin/main` prints nothing). Then push a tag `v<version>` on the merge commit. `.github/workflows/release.yml` checks that the tag matches the version.
4. The workflow builds static musl binaries for Linux x86_64 and aarch64 with cargo-zigbuild, and macOS builds for Apple silicon and Intel with a deployment target of 11.0.
5. Each archive holds `twr`, `LICENSE`, `NOTICE`, `THIRD-PARTY-LICENSES.html` (generated with cargo-about from the dependency graph), `README.md` and `docs/` without `docs/tools/`.
6. The release job writes `sha256sums.txt` (a line naming the release, `# twr release <tag>`, then the checksums of the archives and of the tagged commit's `install.sh`) and signs it and that `install.sh` with the release key (the `release` environment's secret `TWR_RELEASE_SIGNING_KEY`; without it the release fails), signs `sha256sums.txt` with the P-256 key too when there is one ([A P-256 release key](#a-p-256-release-key)), adds build provenance attestations for the four archives (`actions/attest-build-provenance`), and publishes a GitHub Release with `twr-<target>.tar.gz` for each target, `sha256sums.txt`, `install.sh`, their `.sig` files and install instructions, verification included. For a stable release, `desktop.yml` then builds the desktop installers from the same commit, without restoring any cache, and the `desktop-release` job checks them, writes `desktop-sha256sums.txt` (`# twr desktop release <tag>`, then their checksums), signs it with the same key into `desktop-sha256sums.txt.sig`, adds a build provenance attestation for every installer it lists, and attaches them all to the release.

The phone apps are not part of this: their store builds are made and uploaded separately, from `main`, with `.github/workflows/mobile-release.yml` ([mobile.md](mobile.md#publishing)).

A tag with a `-`, such as `v0.2.0-rc.1`, makes a prerelease, which `install.sh` skips unless `TWR_VERSION` names it. Running the workflow by hand with an existing tag rebuilds it and replaces the release's files; a draft release that an interrupted run left behind is published then. That only works when it's started from `main`. A run started from any other branch fails, because a branch could carry a modified workflow.

What the workflow checks:

- The workflow resolves the tag to one commit through the API. Every build checks out that commit, and the release step checks that the tag still points at it before publishing.
- A run for a tag never cancels one in progress for the same tag: it waits for it. GitHub keeps one waiting run per tag, so a newer run replaces the one still waiting, which ends cancelled before it starts.
- Each build checks its binary's architecture with `file`, checks that the musl builds are statically linked, and runs `twr --version`, which must print the tag's version. The arm64 Linux build runs under qemu. The Intel macOS build runs under Rosetta when the runner has it, and otherwise prints a warning.
- Each build job records its archive's SHA-256 as a job output. The release job downloads the four artifacts by name, checks that nothing else arrived, compares each archive with its recorded hash and only then writes `sha256sums.txt`.
- The signatures are checked against the committed public key, `release/signing-key.pub`, before anything is published, so a secret that is not its private half fails the release. `docs/tools/make-signing-key.sh` makes a key pair: the private key stays outside the repository, and the script writes the public key and install.sh's copy of it, and prints the `gh secret set` command and the bytes for `RELEASE_KEY` in `crates/twr-cli/src/main.rs`. The desktop app holds the same public key, as PEM, in `RELEASE_SIGNING_KEY` (`clients/desktop/release-signature.ts`); like `RELEASE_KEY`, a test fails until it matches `release/signing-key.pub`.
- Users check the signatures: `twr update` verifies both with the key built into twr before it runs anything, and `install.sh` verifies `sha256sums.txt.sig` where `openssl` can ([install.md](install.md#the-install-script)). Both also check that `sha256sums.txt` names the release asked for, and `twr update` that it lists the `install.sh` it runs. The desktop AppImage verifies `desktop-sha256sums.txt.sig`, checks that the list names the release, and installs an image only when its SHA-256 is listed; it never installs a release without that signature ([desktop.md](desktop.md#updates)). The `desktop-release` job attaches `latest-*.yml` after everything else, so an updater that sees the metadata finds the signed checksums too.
- The attestations let anyone check where an archive was built: `gh attestation verify <archive> --repo ignaval/twr --signer-workflow ignaval/twr/.github/workflows/release.yml`. The jobs that make them, `release` and `desktop-release`, are the only ones with `id-token: write` and `attestations: write`. Only a tag push makes them: a manual rebuild runs from `main` while it builds the tag's commit, so its provenance would name the wrong source, and the archives it replaces carry no attestation (their signed checksums still hold).
- Third-party code is pinned. Actions use full commit SHAs, with the release in a comment. The Rust toolchain comes from `rust-toolchain.toml`. pip installs zig and cargo-zigbuild from PyPI wheels with `--require-hashes --only-binary :all:`. actionlint, cargo-deny and cargo-about come from their projects' GitHub release archives, each checked against a SHA-256 in the workflow (the one in the release's checksum file) before it is unpacked; to bump one, change the version and take the new hash from the release (`gh release download <tag> -R <owner>/<repo> -p '<archive>*'` into an empty directory, then `shasum -a 256` the archive and compare it with the `.sha256` file). To update an action, look up the new tag's commit (`gh api repos/<owner>/<repo>/git/ref/tags/<tag>`, and follow an annotated tag to its commit) and replace both the SHA and the comment. When bumping cargo-zigbuild or ziglang, take the hashes of the `manylinux` x86_64 wheels from `https://pypi.org/pypi/<package>/<version>/json`.

### A P-256 release key

macOS's `openssl` is LibreSSL, which can't verify Ed25519, so `curl ... | sh` on a Mac installs on the strength of checksums that come from the same place as the archive. The release workflow and `install.sh` support a second signature that LibreSSL checks: ECDSA P-256 over the same `sha256sums.txt`, as `sha256sums.txt.p256.sig` (base64 of the DER signature). The key was made on 2026-11-10 (`release/signing-key-p256.pub`, and `install.sh`'s P-256 block), so releases after v0.3.0 carry the signature. With an empty P-256 block `install.sh` checks nothing where `openssl` can't check Ed25519. To make the key, or to replace it:

1. Make the key pair, with any `openssl` (LibreSSL included): `docs/tools/make-signing-key.sh --p256`. The private key goes to `~/.config/twr-release/signing-key-p256.pem` (or the directory you name); the script writes `release/signing-key-p256.pub` and `install.sh`'s P-256 block (`RELEASE_KEY_P256`, and `PROBE_SIGNATURE_P256`, the probe message signed with the new key), and prints the public key and the next command. Keep a backup of the private key offline.
2. Store it as the `release` environment's secret: `gh secret set TWR_RELEASE_SIGNING_KEY_P256 --env release --repo ignaval/twr < ~/.config/twr-release/signing-key-p256.pem`.
3. Commit `release/signing-key-p256.pub` and `install.sh` through a pull request to `dev`, and release as usual. From the first release whose tagged commit has the public key, the release job signs `sha256sums.txt` with the secret, checks the signature against `release/signing-key-p256.pub` and that the tag's `install.sh` holds the same key, and publishes `sha256sums.txt.p256.sig`. From then on a missing secret fails the release, because `install.sh` would refuse it on a Mac. twr.tools serves `main`'s `install.sh`, which changes with that release's merge to `main`, so the installer that asks for the signature goes live with the first release that has it.
4. Once it is live: on a Mac without OpenSSL 3, `install.sh` refuses `TWR_VERSION` of a release from before the key, which has no P-256 signature ([install.md](install.md#the-install-script) says so). Update the `install.sh` paragraph of [the security model](security-model.md#releases-and-updates) to describe the P-256 check.
5. `twr update` needs nothing for this: it checks the Ed25519 signatures itself, with the key built into twr, and passes the checksums it verified to `install.sh` (`TWR_SHA256SUMS_FILE`), which then checks no signature. To have it check the P-256 signature as well, embed the uncompressed public point that `make-signing-key.sh --p256` prints (65 bytes, for ring's `ECDSA_P256_SHA256_ASN1`) in `crates/twr-cli/src/main.rs` next to `RELEASE_KEY`, and download and verify `sha256sums.txt.p256.sig` where it checks `sha256sums.txt.sig`, for releases that have it.

### Repository settings

These GitHub settings close gaps the workflows can't close by themselves:

- **SHA-pinned actions.** Settings → Actions → General only allows actions pinned to a full commit SHA. The workflows comply.
- **The `release` environment.** The `release` job in `release.yml` runs in it. It deploys only from `v*` tags and `main` (a manual rebuild runs from `main`), and publishing waits for a maintainer's approval.
- **A tag ruleset for `v*`.** Only admins can create, move or delete a `v*` tag, so only they can start a release or change a released one.
- **Branch protection on `main` and `dev`.** Changes go through a pull request with the CI jobs green, admins' too (`enforce_admins`). Force pushes and deletion are refused.
- **Security features.** Private vulnerability reporting (see [SECURITY.md](../SECURITY.md)), secret scanning with push protection, and Dependabot alerts. `.github/dependabot.yml` has Dependabot propose weekly updates of the Cargo dependencies, the clients' npm packages (`clients/package-lock.json`: Electron, electron-updater, node-pty, Capacitor), the Android app's Gradle dependencies and the pinned actions, against `dev`. The iOS app's Swift packages have no entry: `cap sync` writes `CapApp-SPM/Package.swift` from the npm packages, so they move with them.

`docs/tools/github-settings.sh` applies the tag ruleset, the branch protection and the environment's reviewer, and keeps its deployment policy. It lists the required checks by job name: when a job of `ci.yml` is added or renamed, update the list and run the script again. The SHA-pin rule, the environment's deployment policy and the security features are set in the repository's settings.

## Website

[twr.tools](https://twr.tools) is a Vercel project linked to this repository. Each push to `main` that changes `site/`, `install.sh`, `docs/img/`, `clients/packaging/icon.png` or `vercel.json` deploys it. `vercel.json`'s build runs `site/build.sh`, which checks `install.sh` with `sh -n` and copies `site/index.html`, `install.sh` and the images the page shows from `docs/img/` (the conversation recording, desktop and phone, and their still frames) into the output, and the desktop app's icon as `icon.png`, the page's `og:image`. An image the page starts using has to be added to its list: the build fails when the page refers to a file it didn't copy. (Vercel allows `buildCommand` 256 characters, and refuses a longer one before building.) The page is one static file with its CSS and a few lines of script inline, no build step and nothing loaded from another site. Other branches don't deploy. `install.sh` is served as plain text with a 5-minute cache, so a fix reaches users quickly. Every response carries `X-Content-Type-Options: nosniff`, `Referrer-Policy: strict-origin-when-cross-origin`, `X-Frame-Options: DENY` and a Content-Security-Policy that allows the page's own images, inline styles and its one inline script, by that script's SHA-256, and nothing else (no frames, forms or connections). When you change the script, put its new hash in `vercel.json`: the build fails until the hash there matches, and prints the one it wants. `twr.codes` and both `www.` names redirect to `twr.tools` with a 308, keeping the path.

## Screenshots

The still TUI images in the README and [tui.md](tui.md) are real captures:

```sh
docs/tools/make-screenshots.sh
```

The script builds twr and starts a throwaway hub with `TWR_HOME` under `/tmp` and the `fake` runtime for the worker threads. The orchestrator can't be `fake`, so the script writes a small scripted ACP agent (`[runtimes.scripted]`) that answers the two typed messages and sums up each hub update in a sentence. It makes six small git repositories and drives eight threads into different states: waiting on a permission, asking a question longer than a phone's screen, failed, running, done and parked. A second workspace gets a hub of its own and three threads, which the sidebar lists under its card, and a third stays stopped. Then it runs `twr` in a private tmux server, captures the stack view at 160x42, a card selected, the grid view at 160x25, a tile selected, and at 40x20 (a phone) the compact layout's Threads screen, the same screen scrolled to the other workspaces, and the long question open in its popup, with their colors, and converts the captures with `docs/tools/ansi2svg.py`, which uses only the Python standard library. The TUI runs with `TWR_TUI_HIDE_LOAD=1`, which only these scripts set: it never reads the machine's load, so the images never show `busy: …` however loaded the machine is. The hub gets a `PATH` without `claude`, `codex` or `grok`, so no real agent can start. Everything is removed on exit.

It needs git, tmux and python3, and takes about a minute because it waits for the hub's 30-second git snapshot. Set `TWR_SHOTS_KEEP=<dir>` to keep the raw captures, and `TWR_BIN=<path>` to use a twr binary you already built instead of building one.

The animated recording at the top of the README, `docs/img/tui-demo.svg`, is a real session too:

```sh
docs/tools/make-demo.sh
```

Its orchestrator and workers are small scripted ACP agents, `docs/tools/demo/orch.py` and `docs/tools/demo/worker.py`. The orchestrator calls twr's real MCP tools, so it really starts the two threads and relays "allow ratelimit". The workers write and commit files in their worktrees and ask for permissions over ACP, which become cards. The script types into the TUI in a private tmux server, captures the screen about ten times a second, and `ansi2svg.py --frames` turns the captures into one SVG that loops with CSS animation. Each element is drawn once and shown in the frames that have it, so the file stays under 100 KB. Viewers that ask for reduced motion see one still frame, which the script also writes alone to `docs/img/tui-demo-still.svg`. The workers wait on files the script creates, so the script decides when each permission comes up.

It needs git, tmux and python3 and takes about a minute. `TWR_DEMO_KEEP=<dir>` keeps the raw frames and the hub's log, and `TWR_BIN=<path>` uses a twr binary you already built.

The site's recording, `docs/img/tui-conversation.svg` and its phone version `tui-conversation-phone.svg`, is one conversation with the orchestrator, recorded the same way:

```sh
docs/tools/make-conversation.sh
```

The user asks for two threads, answers ratelimit's permission with "allow ratelimit", hears both reports, then asks the orchestrator to send ratelimit a follow-up, which it does with the `send` tool; at the end the script opens ratelimit's transcript, where the follow-up arrives from the orchestrator. A desktop TUI (104x30) and a phone one (46x36) watch the same hub, and each becomes an SVG with a still frame (`-still.svg`, for reduced motion and the site's pause button). The hub runs with a temporary `HOME` and no `TWR_HOME`, so the branches are `twr/<name>` as for any user. The workers run with `--no-push`, so invoice-rounding runs its tests instead of asking to push. The site's hero replays the same messages as HTML. Record with a build of the released code (`TWR_BIN=<path>`), so no unreleased UI shows. It needs git, tmux and python3 and takes about a minute and a half; `TWR_DEMO_KEEP=<dir>` keeps the raw frames.

## Docs

`docs/tools/check-links.py` checks every relative link and anchor in the top-level Markdown files (`README.md`, `SKILL.md`, `CONTRIBUTING.md`, ...) and `docs/`:

```sh
python3 docs/tools/check-links.py
```

[SKILL.md](../SKILL.md) stays at the repository root, where agents look for it. It's the reference for the socket API, events and MCP tools; keep it in step with the code. `crates/twr-docs/tests/skill_drift.rs` checks that it names every socket method in `twr_hub::server::METHODS` and every MCP tool of `twr-mcp`, except the few it lists as not written up yet.
