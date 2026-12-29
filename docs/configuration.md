# Configuration

twr reads `~/.config/twr/config.toml`, or `$XDG_CONFIG_HOME/twr/config.toml`, or `$TWR_HOME/config.toml` when `TWR_HOME` is set. Every key is optional and a missing file means all defaults. An unknown key is an error, so a typo doesn't go unnoticed. The hub reads the file when it starts: restart it after a change.

`twr info` shows what the running hub uses: its boxes and the orchestrator runtime. It also lists warnings about the config the hub started with, such as a short box token, a runtime name that is no runtime (a thread can't start on it) or a config file other users can access.

You can also ask the orchestrator to change a key, as in "turn off suggestions". The hub edits that one value in place, as the TUI's settings do: the file's comments, spacing and every other line stay as they are, and a key the file lacks is added under its table's header. Display and voice preferences change at once; any other key waits for you to confirm a card; `[boxes]`, `hub.tls`, `env` values, command lines and secrets are never changed that way, and lists and tables you edit by hand. Each change says when it takes effect, which for most keys is the next start of the program that reads them. See [orchestrator.md](orchestrator.md#changing-twrs-configuration).

## Workspaces

[Workspaces](workspaces.md) (`twr ws new <name>`, then `twr -w <name>` or `TWR_WORKSPACE`) are separate hubs on one machine that share this file. A workspace you create ignores what belongs to the hub of the one in twr's own data directory (`default`, whatever it is renamed to): `hub.socket` (it has its own socket), `hub.listen` and `hub.tls` (runners connect to that hub), and `[orchestrator] cwd` (its orchestrator works in the workspace's own directory, so a Claude Code orchestrator keeps its own memories). That workspace refuses a `hub.socket` in the directory of the workspaces' sockets (`<socket dir>/ws/`), where it could be one of theirs; `--socket` still works. Restart a workspace's hub (`twr -w <name> hub stop`, then `twr -w <name>`) after a change, like any hub.

## A second instance

For another twr on the same machine, a [workspace](workspaces.md) is usually what you want: it shares this config. `TWR_HOME` moves everything twr keeps, its workspaces included, to another directory with a config of its own, as the tests and the screenshot script do. Run another independent twr with its own home:

```sh
TWR_HOME=~/.twr-work twr
```

The TUI header shows `[.twr-work]` (the resolved home directory's name); the usual instance shows
`[default]`. The label comes from the connected hub, including when you pass `--socket`.
`twr info` shows the same instance name.

| Location | With `TWR_HOME=~/.twr-work` |
| --- | --- |
| Config | `~/.twr-work/config.toml` |
| Hub socket | `~/.twr-work/hub.sock` |
| State and event history | `~/.twr-work/data/twr.db` |
| Worktrees | `~/.twr-work/data/worktrees/` |
| Trash | `~/.twr-work/data/trash/` |
| Hub log | `~/.twr-work/data/hub.log` |

There is no fallback to `~/.config/twr/config.toml`: a missing instance config uses defaults.
Create the directory and write `config.toml` there if you need projects or runtime settings;
you can also copy your usual config. When copying, remove `hub.socket` or give it a unique
path, and remove or change `hub.listen` if another hub already uses its port. `--socket` and
`hub.socket` explicitly override the instance's default socket.

Use the same home for every command targeting that instance, or export it in its terminal:

```sh
export TWR_HOME="$HOME/.twr-work"
twr
twr orchestrator reset
twr hub stop
```

Local worktree directories are separate. New worktree branches in an isolated instance use
`twr/<home-path-hash>/<thread-name>`, so both instances can have `api` threads in the same
repository. Existing threads keep their recorded branches, including through park, resume
and trash restore. This changes new branch names for existing `TWR_HOME` users too: a new
thread looks for its namespaced branch, rather than reusing an old `twr/<name>` branch.
`--no-worktree` and `threads.worktree = false` still share the repository
checkout by choice. Agent installations and their login credentials are shared. A runner
box shared between hubs also shares its remote worktree and branch layout. Remote branches
retain `twr/<name>`: use separate runner homes and repository clones (or separate machines)
for full remote isolation ([runners.md](runners.md)).

Restart each existing hub after upgrading to get the new commands and instance label; no
config migration is needed. Restart an instance after editing its hub config.

## Reference

The values below are the defaults, except where a comment says "example".

```toml
default_runtime = "claude-code"   # claude-code | codex | grok-build | acp:<command> | a [runtimes] name | pty:<command>
stall_after_secs = 600            # foreground/background work silent this long raises stalled; 0 = off
background_timeout_secs = 86400    # stop background-only work without task liveness for 24h; 0 = off
wake_after_secs = 30              # wake a worker idle this long after its background work ended; 0 = off
# Where a project given by its folder name is looked up (see below). Unset = these folders;
# [] = no lookup.
# project_roots = ["~/code", "~/src", "~/projects", "~/dev", "~/Developer", "~/repos", "~/git", "~/workspace"]

[orchestrator]
# effort = "high"                  # runtime reasoning effort (unset: runtime default)
# runtime = "claude-code"         # the first orchestrator; unset = default_runtime
# model = "haiku"                 # unset = [threads] model, else the runtime's default
# cwd = "/home/me"                # its working directory; unset = your home directory
autostart = false                 # start it with the hub instead of on your first message
project_reads = true              # it may read your projects' committed files (false: never)
# read_deny = ["*.sqlite", "config/prod/**"]  # more files it may never read, over the built-in secret names
memory = true                     # it keeps notes across sessions and runtimes (false: no memory tools, nothing loaded)
# account = "personal"           # the first orchestrator's account; unset = the policy default, else the native one
access = "full"                   # its own tools: every tool, like a worker in bypassPermissions; "limited": twr's and a web search

[threads]
default_mode = "auto"             # permission mode for new threads; checked when the hub starts
# model = "sonnet"                # default model for new threads; unset = the runtime's default
thinking = false                  # log agent.thinking events
worktree = true                   # false: threads work in the repository checkout, shared
park_disposable = ["target/", "node_modules/", "dist/", "build/", ".venv/", "venv/",
  "__pycache__/", ".next/", ".cache/", ".gradle/", ".pytest_cache/", ".mypy_cache/",
  ".tox/", "coverage/", ".DS_Store"]
idle_trim_disposable = ["target/", "node_modules/", "__pycache__/", ".pytest_cache/",
  ".mypy_cache/", ".tox/", ".gradle/", ".next/"]  # what an idle trim may delete, of park_disposable
# env = { CARGO_INCREMENTAL = "0" } # added to every worker thread's runtime environment
disk_warn_gb = 10                 # under this many GB free on a box, a disk card; 0 = never
job_slots = 0                     # the machine's job slots for `twr job run`; 0 = its CPUs
# cpu_weight = 20                 # the workers' CPU weight against the rest (systemd: 100); unset = no limit
# memory_high = "8G"              # each worker's memory before it's slowed (systemd MemoryHigh); unset = none
idle_compaction = "after_expiry"  # compact a large expired context before sending; "before_expiry" also compacts idle ones; "off"

[trash]
keep_days = 7                     # deleted threads stay in the trash this long; 0 = purge at the next check

[log]
retention_days = 30               # agent events of turns older than this leave twr.db (7 at least)
archive = true                    # into archive.db beside it; false = they are deleted

[projects.api]                    # example
repo = "/home/me/code/api"        # the repository
# runtime = "codex"               # runtime for this project's threads; unset = default_runtime
# box = "gpu"                     # run this project's threads on a remote box by default
# worktree = false                # overrides [threads] worktree for this project
# env = { CARGO_TARGET_DIR = "/home/me/.cache/api-target" }  # over [threads] env, for this project
# base = "dev"                    # the branch its threads merge into: ahead/behind and conflicts on their cards
# trim_idle_after = "24h"         # trim the build output of its threads idle this long (90m, 24h, 2d)
# idle_trim_disposable = ["target/"]  # replaces [threads] idle_trim_disposable for this project
# codex_auto = "ask"              # overrides [codex] auto for this project's threads
# account = "work"               # its threads' account on every runtime: a name, a glob, a list (accounts.md)
# accounts = { codex = "team" }   # per runtime; replaces `account` there
# exclude_accounts = ["personal"] # never these accounts

[loops]                           # review and implementation loops (usage.md#loops): the first settings card, profiles, limits
profile = "high"                  # low | medium | high | a [loops.profiles.<name>]
implementer = "thread"            # "thread" (the thread's own model), or runtime[:account]/model[:effort]
reviewer = "auto"                 # "auto" (another model family than the implementer's), or runtime[:account]/model: claude-code, codex, grok-build, or an ACP preset with a review table
workers = "claude-opus-5-6:high"  # the implementer's subagents, model[:effort], where its runtime has them
commit = "end"                    # implementation loops: end | per-round | none
sweep = "thread"                  # who audits the sweep's rules: "thread" or "runs" (a reviewer run per rule)
max_audit_runs = 4                # with sweep = "runs": audit runs at once, per loop (1 to 32)
round_timeout = "1h"              # a review run that takes longer fails (a minute at least)
max_rounds_per_tier = 25          # the backstop: a tier this many rounds long ends the ladder (1 to 100)
offer_review = true               # the apps' Review loop button on a finished turn with changes

[loops.profiles.high]             # the built-in low, medium and high can be overridden key by key
plan_check = "contracts"          # implementation loops: never | contracts | always
tiers = ["medium", "xhigh"]       # the reviewer's effort per tier, in order; or { effort = "medium", max_rounds = 1 }
sweep = true                      # audit this loop's findings as named rules after the ladder
verify = { rounds = 5, effort = "xhigh" }  # capped verification rounds

[codex]
auto = "auto_review"              # a Codex thread in `auto` whose sandbox says no: Codex's "auto_review" agent decides (the default), "ask" you, or "never" run it

[accounts.claude-code.work]       # example: an account (accounts.md); `twr account add` can record one instead
# dir = "~/.claude-work"          # unset = ~/.local/share/twr/accounts/claude-code/work
# share = "config"                # what `twr account add` links into it from the native directory: config | none

[accounts.claude-code.personal]   # example
native = true                     # names the native account (the runtime's own directory)

[account_policy.claude-code]      # example
# default = "personal"            # the account of threads nothing pins; unset = the native one

[notify]                          # the hub runs a command when something needs you; see notifications.md
# command = ["notify-send", "--app-name=twr", "{title}", "{body}"]  # unset = off; no shell; {title} {body} {workspace}
events = ["permission", "question", "confirm", "error", "review", "hung", "offline", "report", "reply"]  # add "stalled" for stalls
detail = false                    # true: what's asked or reported goes along (it may hold secrets)
timeout_secs = 30                 # the command is ended after this long (1 to 600)

[tui]
mouse = true                      # the TUI selects and copies text; false = the terminal's own selection
animate = true                    # the working icon moves; false = a still _ marker
card_order = "stable"             # "attention": the most recently active thread first, every move at once
compact_width = 60                # narrower, one screen at a time (a phone); 0 = never
suggest = true                    # a small model suggests your next message after a turn; false: none
suggest_model = { claude-code = "claude-haiku-5-5", codex = "gpt-6-luna" }  # small models only
summaries = true                  # the same small model sums up a thread's routine updates in one line
summary_every = "5m"              # at most one summary per thread this often (1m at least)
colors = "auto"                   # "256", "16" or "none"; auto: from NO_COLOR, COLORTERM and TERM

[tui.notify]
terminal = "off"                  # bell | osc9 | osc777: alert the terminal when something needs you
when = "unfocused"                # always: also while the terminal has focus
events = ["permission", "question", "confirm", "error", "review", "hung", "offline", "report", "reply"]  # add "stalled" for stalls

[speech]                          # reading aloud, on the machine you listen on; see read-aloud.md
engine = "auto"                   # say (macOS) | avspeech (macOS) | spd (Linux) | command; auto: say, else spd if installed
voice = ""                        # the engine's voice; empty = the system's default
rate = 0                          # words per minute, 80-500; 0 = the engine's default
volume = 1.0                      # 0.0-1.0 (avspeech, spd)
read = ["replies", "commentary"]  # replies: a turn's last text; commentary: texts before it; add "attention" to hear "api needs your permission"
turn_from = "all"                 # mine: only the turns you started
code = "announce"                 # read | skip: what a code block reads as
paths = "short"                   # full: paths as written
catchup_secs = 120                # after a disconnect, messages older than this are counted, not read
local = "auto"                    # on | off: the TUI speaks by itself (auto: not under SSH or mosh)
command = []                      # engine = "command": a program and its arguments (no shell), text on stdin

[voice]                           # speech to text for voice mode, on the machine with the microphone; see voice.md
engine = "auto"                   # whisper | command; auto: whisper if whisper-cli and the model are there, else command if set
whisper = ""                      # whisper.cpp's CLI; empty = whisper-cli (or whisper-cpp) on PATH
model = ""                        # the ggml model; empty = voice/ggml-base.en.bin in the data directory
language = "en"                   # as whisper names it, or "auto"
command = []                      # engine = "command": a program and its arguments (no shell), 16 kHz WAV on stdin, text on stdout
timeout_secs = 60                 # how long one recording may take to recognize (1-600)
pause_ms = 2000                   # hands-free: the silence that ends a message, in ms (500-10000)
listen_while_speaking = false     # hands-free listens while replies are read aloud (talk over them; for headphones)

[runtimes.gemini]                 # example: an ACP agent under a short name (--runtime gemini)
acp = "gemini --experimental-acp"
attach = "gemini --resume {session}"  # optional: what `twr attach` runs; also takes {mode}

[runtimes.codex-acp]              # example: Codex over ACP (codex-acp 2.6.0), a loop reviewer
acp = "codex-acp"
[runtimes.codex-acp.review]       # optional: makes it a loop reviewer (usage.md#acp-reviewers)
mode = "read-only"                # required: the agent's own read-only mode id, as its ACP session reports it
models = ["gpt-6.1-sol"]          # optional: the models the settings editors offer; none: any model id
efforts = ["low", "medium", "high", "xhigh", "max"]  # optional: the efforts it takes; none: a round's effort is not passed

[runtimes.claude-acp]             # example: Claude Code over ACP (claude-agent-acp 0.107.0)
acp = "claude-agent-acp"
[runtimes.claude-acp.review]
mode = "plan"                     # read-only by the model's discipline only: see the note below
models = ["sonnet", "opus"]
efforts = ["low", "medium", "high", "xhigh", "max"]

[hub]
# socket = "/run/user/1000/twr/hub.sock"  # unset = the standard location
# listen = "127.0.0.1:7878"       # WebSocket for runners; off when unset
# A non-loopback listen address needs one of these:
# tls = { cert = "hub.pem", key = "hub.key" }   # serve wss:// (PEM files)
allow_insecure_remote = false     # true: plain ws:// on the network (events in clear text)
connectivity_check_secs = 30      # how often the hub checks it reaches the internet; 0 = never
# connectivity_targets = ["api.anthropic.com:443"]  # host:port it connects to (any one answering
                                  # is enough); unset = the proxy of HTTPS_PROXY / ALL_PROXY when
                                  # set, else api.anthropic.com, api.openai.com and api.x.ai on 443

[boxes.gpu]                       # example: a box the hub reaches over SSH; see runners.md
transport = "ssh"                 # the hub connects to it; unset = "token" (its runner connects to the hub)
ssh = "me@gpu-box"                # where; also used by `twr attach` for threads on that box
# build = "0123456789abcdef"      # the twr build `twr box install` put on a box of another OS or CPU

[boxes.gpu.projects.api]
repo = "/srv/code/api"            # where that project lives on the box (`twr box project gpu api` finds and writes it)
# runtime = "codex"               # runtime for this project's threads on that box
# account = "work"               # also accounts, exclude_accounts: replace the project's on that box

[boxes.sandbox]                   # example: a container the hub reaches through docker exec
transport = "command"
command = ["docker", "exec", "-i", "twr-sandbox"]            # never through a shell; `sh -c ...` is appended
terminal_command = ["docker", "exec", "-i", "-t", "twr-sandbox"]   # for `twr box login`, `twr box project --clone`

[boxes.lab]                       # example: a box whose runner connects to the hub
token = "..."                     # the runner presents this; never logged; `twr runner token` makes one
ssh = "me@lab-box"                # used by `twr attach` for threads on that box
```

## Notes on some keys

`[accounts.<runtime>.<name>]`, `[account_policy.<runtime>]`, `[orchestrator] account` and a project's `account`, `accounts` and `exclude_accounts` are about several logins per runtime; see [accounts.md](accounts.md). Accounts work for `claude-code`, `codex` and `grok-build`. A pin that names an account the runtime doesn't have refuses the thread. `default_runtime` and a project's `runtime` take a runtime alone: write an account as `accounts.<runtime>` or `[account_policy.<runtime>] default` (only `[orchestrator] runtime` takes `claude-code:work`).

`[orchestrator] project_reads` (default `true`) lets the orchestrator read your projects' committed files, and `read_deny` lists more file names it may never read, as globs: `*` within a path part, `**` across parts, `?` one character. A pattern without `/` matches a file name, `*.sqlite`, and one with `/` a path from the repository's top, `config/prod/**`. They add to the built-in secret names and never remove one. See [Reading your projects](orchestrator.md#reading-your-projects).

`[orchestrator] memory` (default `true`) lets the orchestrator keep notes across its sessions, on any runtime, in the workspace's data directory. `false` refuses its memory tools and loads nothing into its sessions; the notes stay, and `twr memory` still shows and changes them. See [orchestrator.md](orchestrator.md#memory).

`default_runtime`, `[projects.<name>] runtime` and `[orchestrator] runtime` take the same values as `twr thread new --runtime`. `claude` is short for `claude-code` and `grok` for `grok-build`, unless a `[runtimes.<name>]` preset has that name. A name that is no runtime is an error that names the key, when twr reads the file. `[orchestrator] runtime = "none"` runs the hub without an orchestrator. A thread's runtime is the one given on the command line, else its project's, else `default_runtime`. See [runtimes.md](runtimes.md).

`project_roots` lists the folders where `twr thread new <name>`, the TUI's `/new <name>` and the orchestrator look for a project given by its folder name, when that name isn't a `[projects]` entry. Like `default_runtime`, it's a top-level key, so it goes above the first `[section]`. A leading `~` is your home directory, and every other entry must be an absolute path. twr looks for a git repository, a folder with `.git` at its top, at `<root>/<name>` and one level deeper, at `<root>/<group>/<name>`, as in `~/code/acme/api`. The middle folder can't be a git repository itself, so nothing inside a repository is found, and hidden folders are skipped. An exact name match wins. Only when there's none does a match that ignores case count. Exactly one match is used as if you had given its absolute path. Several matches, or none, are an error that lists the candidates or the folders searched. Folders that aren't git repositories are never used. The search reads at most 2048 folders. Unset, it uses the folders in the reference above that exist. `~/Documents/GitHub` isn't among them, because reading `~/Documents` makes macOS ask for permission, and neither is `~/work`, which often holds documents rather than code; add them if you keep repositories there. `project_roots = []` turns the lookup off. The lookup only searches the hub's own machine: a thread on a remote box (`--box`) needs a configured project or an absolute path on that box.

`[loops]` sets what the first settings card of a [loop](usage.md#loops) shows, and the profiles and limits every loop uses. It is not the saved settings and never starts a loop: the first loop still shows its card, and what you answer there (or save with `twr loop settings`) is kept in the hub's log and used from then on, whatever `[loops]` says later. A key that doesn't parse is refused when the hub starts. `reviewer = "auto"`, the default, has the card show a reviewer of another model family than the implementer's: Codex for a Claude implementer, Claude Code for a GPT one, and for any other whichever of the two is installed and logged in, Claude Code first ([usage.md](usage.md#the-first-run-the-settings-card)). A `reviewer` you name is shown whatever the implementer is. A profile is a ladder of tiers, each a reviewer effort (`"medium"`), or `{ effort, max_rounds }` to cap that tier's rounds; the ladder ends when its last tier converges (a round with no findings, or only findings already in the ledger), after two rounds in a row with nothing of a new class, or at `max_rounds_per_tier`. Then the sweep, when `sweep = true` and the ladder found something the thread fixed, and up to `verify.rounds` verification rounds at `verify.effort`. The built-in profiles are `high` (tiers `medium` then `xhigh`, sweep, 5 verification rounds at `xhigh`), `medium` (`medium`, sweep, 2 at `xhigh`) and `low` (one `medium` round, no sweep, 1 at `medium`). A table named after one of them, `[loops.profiles.high]`, replaces only the keys it gives; a profile of your own (a name of 1 to 32 lowercase letters, digits, `-` and `_`, starting with a letter) gives `tiers` and `verify`, and its `plan_check` defaults to `contracts` and its `sweep` to `true`. A loop keeps the profile it started with. The efforts a profile names must be ones its reviewer's runtime takes, or the settings card says what to change. The reviewer's effort is always the round's, from the profile. Loop prompts' templates can be replaced by files in `loops/templates/` beside this file: `goal.md`, `triage.md`, `correction.md`, `sweep.md`, `report.md` and `review.md`, and an implementation loop's `plan.md`, `plan-review.md`, `plan-triage.md`, `implement.md`, `impl-review.md`, `impl-report.md`, and `commit.md` (the commit's wording in the report and its correction). `commit` (`end`, `per-round`, `none`) is what an implementation loop commits, and a profile's `plan_check` when its plan is reviewed before any code ([usage.md](usage.md#implementation-loops)). `sweep` is who audits the sweep's named rules on the first card: `thread` (the thread, with its own read-only subagents where its runtime has them) or `runs` (the hub runs one read-only audit run per rule on the reviewer's model, at the profile's verification effort, up to `max_audit_runs` at once per loop, and the thread verifies their reports: one reviewer call per rule, a dozen at most). Like the other keys it only fills the first card; the saved settings carry their own `sweep`. With `runs`, `rules.md`, `audit.md` and `sweep-verify.md` replace the rules turn's, the audit run's and the verification turn's prompts.

`[orchestrator] access` is what the orchestrator may do with its own tools. `"full"`, the default, runs it like a worker in `bypassPermissions` on every runtime but a generic ACP agent, in every turn: its runtime's shell, files and web and your MCP servers, with nothing asking first, so it does simple tasks itself (a lookup, a quick command, a pull request's checks, an image you send it) and hands project work to workers; a Claude Code orchestrator's file tools still may not write twr's own files. `"limited"` gives it twr's tools and a web search only: no shell, no file tools but Claude Code's memory directory, none of your own MCP servers. A config file without the key gets full access, also one written before full access became the default. The hub starts with it, and you can change it while the hub runs without a restart (`/access` in the TUI, `twr orchestrator access`, the apps' Settings), which writes it back here; see [orchestrator.md](orchestrator.md#changing-the-level). A change by hand applies when the hub restarts. See [orchestrator.md](orchestrator.md#full-access) and [security-model.md](security-model.md#full-access) for what full access gives up.

`[orchestrator] effort` sets the first orchestrator’s reasoning effort, validated against its runtime. Unset uses the runtime default.

`[orchestrator]` only picks the first orchestrator. After `twr orchestrator use`, or a change of its model or effort (`twr model orch`), the choice is kept in the event log and survives hub restarts. See [orchestrator.md](orchestrator.md).

When `[orchestrator] runtime` isn't set and no orchestrator exists yet, the TUI asks which agent should run it the first time it opens. See [tui.md](tui.md#choosing-the-orchestrator).

The TUI reads `[tui]` when it opens; the hub ignores it. Its [settings](tui.md#settings) (`/settings`) change `suggest`, `summaries`, `card_order`, `colors`, `compact_width` and `[tui.notify] terminal` while it runs and write them back here, changing that one line and nothing else of the file, or leave the file alone and say why when they can't be sure of that. With `mouse = true` the TUI captures the mouse: a drag copies text from one pane, without borders, and the wheel scrolls. Shift-drag, or Option-drag in iTerm2, still uses the terminal's own selection. `/mouse` toggles it while the TUI runs. See [tui.md](tui.md#mouse).

`animate = true` animates the working cursor on whatever is running a turn: worker cards, grid tiles, and the main pane's header while the orchestrator or the thread you dived into works, plus the cursor where that thread's next text will appear. The TUI then redraws about eight times a second, but only while an icon is on screen. With `false` the same places show a still `_` and the TUI redraws only when something changes. The desktop and mobile apps' conversation cursor follows it too ([desktop.md](desktop.md#workflows-and-cli-coverage)). See [tui.md](tui.md#what-is-working).

`card_order = "stable"`, the default, keeps the cards in place: the cards that need you go by their items (most urgent, then oldest, first), and within the other groups (working, failed, done, idle, parked) cards stay in the order their threads were created, a card that comes to need you goes to the top at once, and any other move waits a few seconds and until no card is selected, no popup is open and the mouse isn't over the cards. `"attention"` is the older order: within a group, the most recently active thread first, and every move right away. Cards have a fixed height with either. See [tui.md](tui.md#stack-view).

`[notify]` has the hub run a command of yours when something needs you, with or without a TUI open: a push to your phone through ntfy, a Slack message, a desktop notification. It's off until `command` is set. The command gets the title and body as arguments (`{title}`, `{body}`, `{workspace}`) and the details as JSON on stdin. Every workspace's hub runs it, and nothing goes out while you use a TUI. See [notifications.md](notifications.md) for the rules and recipes.

`compact_width` is the width, in columns, below which the TUI shows one screen at a time: the conversation, what needs you, or the threads, switched with `/c`, `/n` and `/t`. It's meant for a phone over SSH or mosh. 0 turns it off; `/compact on|off` overrides it while the TUI runs. See [tui.md](tui.md#on-a-phone).

`suggest` (on by default) has the TUI suggest your next message: after a turn of the thread you see ends, the hub asks a small model, through Claude Code's or Codex's CLI with your login, for a likely next message, which shows as ghost text in the empty input box until Tab or → takes it. The thread's own runtime answers when it is one of those two, else Claude Code, and the other only once the first turned out unable to run at all (from the next suggestion on). It sends that turn's prompt and the end of its reply to that runtime's provider (Anthropic or OpenAI), counted toward your plan's usage on a subscription (about $0.0002 a suggestion at list price with an API login): the TUI says where it goes the first time a suggestion is due, before it asks for one. The desktop app shares this setting and shows the suggestion as the empty message box's placeholder, taken with Tab or → as in the TUI. Without either CLI, or a login, on the hub's machine nothing is sent, and the TUI says so once. Set `suggest = false` to turn them off. `suggest_model` names the model for each runtime: `claude-code` (`claude-haiku-5-5` by default; any name `claude --model` takes) and `codex` (`gpt-6-luna` by default; any name in `codex debug models`); a plain string names Claude Code's. Only small models: a Claude Code model that isn't a Haiku, or a Codex one that isn't a Luna, mini or nano, is never used, nor replaced by the other runtime, and the hub warns about it when it starts (`hub.info` `warnings`). `/suggest on|off` turns it on or off while the TUI runs. See [tui.md](tui.md#suggestions).

The TUI folds a thread's routine updates in the orchestrator conversation (interim reports, background work finishing, the hub waking it) into one row; `summaries` (on by default) has the same small model write that row's text: one line on where the thread is. The hub sends it the thread's name, state, what it is doing now and the text of those updates, never an item, a message of yours or a prompt, to the provider of the runtime that answers, with `suggest_model`'s models, at about what a suggestion costs. `summary_every` (`"5m"` by default, `"1m"` at least) is the shortest time between two summaries of one thread; a thread whose updates and activity didn't change gets none. The TUI says what summaries send the first time one is due, before it asks. With `summaries = false`, or without a CLI or login, the row reads as the newest update and how many there were. `/summaries on|off` turns them on or off while the TUI runs. See [tui.md](tui.md#routine-updates-and-summaries) and [security-model.md](security-model.md#thread-summaries).

`colors` says how deep the TUI's colors go. `"auto"` (the default) decides when the TUI opens: none when `NO_COLOR` is set and not empty, else 256 when `COLORTERM` is set or `TERM` says so (`xterm-256color`), else 16 for a `TERM` with only those (`linux`, `xterm`, `screen`, ...), else 256. `"256"`, `"16"` and `"none"` set it. With 16, threads have no color of their own; with none, the TUI uses bold, dim, reverse video and border shapes only. See [tui.md](tui.md#colors).

`[tui.notify]` has the TUI alert its terminal, with a bell or a desktop notification, when something needs you and the terminal isn't focused. The TUI reads it from the config of the machine it runs on. See [tui.md](tui.md#notifications).

`default_mode` is passed to the runtime as its permission mode. The default, `auto`, is the agent's own auto mode: the agent decides which tool calls need asking, and whatever it asks comes to you as a permission card, except that a Codex thread's reviewer agent answers what its sandbox doesn't allow (`[codex] auto`, below). twr itself still never answers a prompt. Set `manual` to have every edit and command that needs approval ask you. It isn't free text. The hub checks it when it starts and keeps it in its canonical spelling. An unknown mode is a config error and the hub doesn't start. Creating a thread on a runtime that can't take the mode fails. `twr mode <thread> <mode>` changes one thread's mode later. The orchestrator never runs in `auto`, whatever this says: it only asks. [runtimes.md](runtimes.md#permission-modes) lists the modes and how each runtime maps them.

`[codex] auto` decides who answers when a Codex thread in `auto` asks to run a command its sandbox doesn't allow: `auto_review` (the default) lets Codex's own reviewer agent approve or deny it without asking you, and the thread's transcript shows each decision; `ask` makes it a permission card for you; `never` asks nobody, so the command fails. `[projects.<name>] codex_auto` overrides it for that project's threads, and other runtimes and modes ignore both. `auto_review` lets commands run outside the sandbox that you never see first: set `auto = "ask"` to answer them yourself; [runtimes.md](runtimes.md#who-answers-when-the-sandbox-says-no) and [security-model.md](security-model.md#codex-auto) say what each value allows.

`park_disposable` lists ignored paths that parking may delete along with a clean worktree. `name/` matches any directory with that name, and `name` matches any path component. Any other ignored file keeps the worktree. On Linux and macOS, deleting a thread deletes the same entries (its build output) instead of moving them to the trash, unless one holds a git repository or might ([usage.md](usage.md#delete-threads)). On other systems they go to the trash with the rest. `twr trim` deletes them too. See [worktrees.md](worktrees.md).

`idle_trim_disposable` narrows what an idle trim (`[projects.<name>] trim_idle_after`) deletes, in the same syntax: an ignored entry goes only when one of its path components is named by both lists. A `build/` that `park_disposable` names, inside a directory only `idle_trim_disposable` names, stays. The default keeps to what a build always makes again, so an unattended trim leaves `dist/`, `build/`, `.cache/`, `.venv/` and `coverage/` alone. `twr trim`, the disk card, parks and deletions ignore it. `[projects.<name>] idle_trim_disposable` replaces it for one project, and `[]` makes that project's idle trims delete nothing. An entry that can't name a file or directory (empty, `..`, a `/` inside) is a config error. See [worktrees.md](worktrees.md#disk-use).

`[threads] env` sets environment variables for the runtime of every worker thread (not the orchestrator), and `[projects.<name>] env` sets them for that project's threads, over `[threads] env`. A project's threads are the ones made with its name. A thread made from a repository path is not one of them, even when its folder has the same name. The agent's processes inherit them, so its builds and tests do too. They're read when the hub starts and applied each time a thread's runtime starts, existing threads included. There's one exception: a thread made before twr began recording which project a thread was made for gets `[threads] env` but not its project's `env`, until it's made again. Values are taken as they are, without `~` or `$VAR` expansion. Names starting with `TWR_` are twr's own and are refused. Build settings are the typical use, such as `CARGO_INCREMENTAL = "0"`, or a `CARGO_TARGET_DIR` shared by a project's threads (see [development.md](development.md#disk-usage) for the trade-offs), or a make jobserver every thread's builds share ([recipes.md](recipes.md#a-shared-jobserver-for-make-and-cargo)). A thread on a remote box gets the same variables there. That is also how a thread on a linked runner gets a variable the runner's service doesn't pass on to its agents, such as a proxy URL with a user name and password, which the service gets without them ([runner-links.md](runner-links.md#the-services-environment)): the value is then in this file, so keep it readable by you only.

`job_slots` is how many job slots the machine has: every job (`twr job run`) takes as many as it asks for (1 by default) while it runs, and waits for them in turn. Every twr hub of this home (its workspaces too) shares the pool, a lock file per slot in `<data dir>/job-slots/`. 0, the default, is the machine's CPUs. See [usage.md](usage.md#jobs).

`cpu_weight` and `memory_high` limit the workers on the hub's machine. Both are off by default. See [usage.md](usage.md#resource-limits).

`idle_compaction` is what the hub does when a worker's prompt cache has expired and its context is large (200 000 tokens or more; only Claude Code reports a cache). With `"after_expiry"`, the default, the hub automatically compacts before your message or the orchestrator's goes to such a worker, then continues with the queued messages. It asks no question. The former `"ask"` value is accepted as an alias for this automatic behavior. `"before_expiry"` also compacts an idle worker's context within the 5 minutes before a cache of an hour or more expires, so the compaction reads it from the cache. `"off"` does neither. `twr compact <thread> --offers on|off` turns automatic compaction on or off for one thread. Any other value is a config error. See [runtimes.md](runtimes.md#the-prompt-cache).

`disk_warn_gb` is the free disk, in GB, under which the hub raises a disk card for a box: how much is left where the box keeps its worktrees, and the idle threads whose build output `Trim` would delete. The TUI's status bar says so too while it lasts, and `twr box doctor` warns under it. 0 turns them off. See [worktrees.md](worktrees.md#disk-use).

`[trash] keep_days` is how long a deleted thread's worktree, record and branch stay in the trash of its box before the hub purges them. The hub checks when it starts and every hour, on every box that is online; a box that is offline is purged at the first check after it reconnects. `twr trash empty` purges sooner, and `twr trash restore` brings a thread back until then. See [usage.md](usage.md#trash).

`[log]` is what the hub keeps of its log in `twr.db`. What threads, turns, items, reports and decisions are (the control events) always stays. What the agents said, thought and did (the agent events) moves out of `twr.db` into `archive.db` beside it once nothing reads it any more: a deleted thread's once its trash item is purged, and of any other thread, each turn's that ended more than `retention_days` ago and whose report (or, for the orchestrator, its outcome) is recorded. Each turn's final reply, every thread's last turn, and blobs a row that stays still points to stay. `retention_days` is 30 by default and at least 7: a remote box's recorded commands are resent for 6 days, and a resend reads its turn's events; twr refuses a config with less. With `archive = false` those events are deleted instead. The hub looks every hour and moves them once 2 000 or more can go; `twr log compact` does it now, and `twr log stats` says how big the log is and what would move. `twr events` reads archived events too; transcripts and the TUI's dive show an old turn's final reply but not its tool calls. An older twr (0.2.0 and before) refuses a config with a `[log]` table. See [architecture.md](architecture.md#archive-and-prune).

A `[runtimes.<name>]` name is 1 to 64 letters, digits, `-`, `_` or `.`, and can't be a built-in runtime name: `claude-code`, `codex`, `grok-build`, `acp`, `pty` or `fake`. `acp` is required. `attach` must contain `{session}`, which becomes the session id. `{mode}` becomes the thread's permission mode. twr refuses to attach a thread in a restricted mode, such as `plan`, through a template without `{mode}`, since the agent's CLI would then start in its own wider default mode. twr resolves the preset when the thread is created, so a later config change doesn't change an existing thread.

`[runtimes.<name>.review]` makes the preset's agent a reviewer for loops ([usage.md](usage.md#acp-reviewers)). Without it, the preset can't review: the settings refuse it with `acp preset <name> names no read-only mode`, and the editors show it disabled with that reason. `mode` is required: the agent's own id of its read-only permission mode, exactly as its ACP session reports it (letters, digits, `.`, `_`, `:` and `-`). Each review run starts the preset's `acp` command in the thread's worktree, opens one ACP session, asks for that mode, and refuses the session before sending the prompt unless it reports that mode or another read-only one twr knows (`plan`, `read-only`, `dontAsk`). An agent that reports no mode at all can't review this way. A mode twr knows lets the agent act (`default`, `acceptEdits`, `auto`, a bypass mode such as `yolo`) is refused as a review mode. `models` lists the models the settings editors offer; a reviewer setting must name one of them, and with none listed any model id is taken. Either way the run sets the model over ACP, so the agent must report a model option. `efforts` lists the reasoning efforts it takes, set over ACP as its `thought_level` option; the profile's tiers and verification must name efforts from the list. Without `efforts` a round's effort is not passed, and the agent uses its own. An ACP preset takes no account, and `[loops] reviewer` may name a preset only if it has a `review` table. twr reads the table when each round runs. Check which modes your agent's session reports (its `modes` or its mode config option) before you name one: the first line of a round's log (`twr: the agent reported {...}`) lists them.

The two examples were verified with real review and implementation loops on 2026-11-14. Both agents are published on npm by the Agent Client Protocol project (the packages Zed published as `@zed-industries/claude-code-acp` and `@zed-industries/codex-acp` until they were renamed), and each runs on your own login of the CLI it wraps:

- `codex-acp` is `@agentclientprotocol/codex-acp` 2.6.0 (`npm install --prefix <dir> @agentclientprotocol/codex-acp@2.6.0`, then point `acp` at `<dir>/node_modules/.bin/codex-acp`). It reports its modes `read-only`, `workspace-write`, `agent` and `agent-full-access`, both as `modes` and as a `mode` config option, its models as a `model` option (`gpt-6.1-sol`, ...) and its efforts as a `reasoning_effort` option. In `read-only` it runs commands in Codex's read-only sandbox without asking, and a write fails there (`Operation not permitted`).
- `claude-agent-acp` is `@agentclientprotocol/claude-agent-acp` 0.107.0, installed the same way. It reports `default`, `acceptEdits`, `plan`, `auto` and `bypassPermissions` the same two ways, its models as aliases and ids (`sonnet`, `opus`, ...) and its efforts as an `effort` option. `plan` is read-only only as far as the model keeps to plan mode: in it, Claude runs shell commands it judges safe without asking (`git log`, `cat`, the repository's tests with `python3 -B -m unittest`), and so does anything the user's or the repository's Claude Code allow rules allow (it reads `.claude/settings.json` of the repository it reviews). In every real run the model refused to write, but no permission request reached twr for those commands. It also writes its plan to `~/.claude/plans/`, outside the worktree. If you want a Claude reviewer that has no shell at all, use the built-in `claude-code` reviewer, which runs with only its Read, Grep and Glob tools.

twr checks the thread's working tree before and after every ACP review run, and fails a run that changed it, whatever it answered ([usage.md](usage.md#acp-reviewers)). Grok's `grok agent stdio` (grok 1.0.70) reports no permission mode over ACP, so it can't review as a preset; use the built-in `grok-build` reviewer for Grok.

`[boxes.<name>] token` must be at least 16 characters long. The hub refuses to start with a shorter one, and warns about one shorter than 32 in its log and in `twr info`. Other commands still load such a config, so after an upgrade `twr hub stop` still stops the old hub. To fix it, put a new token from `twr runner token` (64 characters) in the config and in the runner's token file, restart the hub (`twr hub stop`, then `twr`) and the runner. A config that holds a box token or a `[notify]` command holds a secret: keep it private with `chmod 600`. The hub warns at start, in its log and in `twr info`, when other users can access it (any group or other permission bit). `twr box add <name> --dial-in` writes a token box with a new token to `boxes.toml` instead (mode 0600), and `twr box token` shows or replaces it. Both files are checked for that warning, each for its own secrets: a token in `boxes.toml` is never blamed on `config.toml`. See [runners.md](runners.md#dial-in-boxes).

`[boxes.<name>] ssh` is a destination `ssh` understands: `user@host` or a host from `~/.ssh/config`. Extra `ssh` options may come before it (or after it), separated by spaces, as in `-p 2222 me@host`. They may set how ssh reaches the box: `-p`, `-i`, `-J`, `-F`, `-l`, `-4`, `-6`, `-C`, `-q`, `-v`, `-e`, `-b`, `-c`, `-m`, `-B`, `-I`, `-P`, and `-o` options such as `Port`, `IdentityFile`, `ProxyCommand` or `ProxyJump`. They may not forward anything, run a local command, share a connection or change what ssh runs or how, which twr decides (every ssh twr runs for a box, `twr attach`'s included, turns forwarding off; [security-model.md](security-model.md#ssh-boxes)): `-A`, `-X`, `-Y`, `-K`, `-L`, `-R`, `-D`, `-W`, `-w`, `-M`, `-S`, `-O`, `-N`, `-s`, `-f`, `-t`, `-T`, `-n`, `-G`, `-Q`, `-V`, `-E`, `-y`, and `-o` with `ForwardAgent`, `ForwardX11`, `ForwardX11Trusted`, `GSSAPIDelegateCredentials`, `LocalForward`, `RemoteForward`, `DynamicForward`, `ClearAllForwardings`, `Tunnel`, `TunnelDevice`, `PermitLocalCommand`, `LocalCommand`, `BatchMode`, `StdinNull`, `RequestTTY`, `RemoteCommand`, `SessionType`, `ForkAfterAuthentication`, `ControlMaster`, `ControlPath`, `ControlPersist`, `Include`, `Match` or `Host` (in any case). Neither may `--` or a second word that isn't an option, which ssh would run on the box. twr reads the options as ssh does (`-qA` is `-q -A`, `-oForwardAgent=yes` is `-o ForwardAgent=yes`, `-o =ControlMaster=yes` sets `ControlMaster`), and refuses an `-o` whose option name it can't read. An SSH box with such a value is refused wherever the config is read, `twr box add` included; a token box's (only `twr attach` uses it) is refused when the hub starts or adds the box.

`[boxes.<name>] transport` says how the hub and the box find each other. `"ssh"`: the hub connects to the box over ssh, installs twr there and runs a box daemon ([SSH boxes](runners.md#ssh-boxes)); such a box needs `ssh` and has no `token`. `"command"`: the hub runs the box's `command` and speaks the same box protocol over its stdin and stdout, as over ssh ([Container boxes](runners.md#container-boxes)); such a box needs `command` and has neither `token` nor `ssh`. `"token"`, or no `transport`: the box's runner connects to the hub's listener with the box's `token` ([Dial-in boxes](runners.md#dial-in-boxes)). `[boxes.<name>] build`, on SSH and command boxes only, is the build id (16 lowercase hex digits) of the twr that `twr box install` put on a box of another OS or CPU, which the hub runs there; a box of the hub's own OS and CPU runs the hub's build whatever it says.

`[boxes.<name>] command` (command boxes only, and required there) is the program and its arguments, an array of strings: `["docker", "exec", "-i", "<container>"]`. The hub runs it without a shell, with `sh`, `-c` and its script appended, from its own environment, without a terminal. At least one word, none empty and none with a NUL. Programs that hand their arguments to a shell on the far end are refused: a program named `ssh`, one whose first argument is `ssh` (`tailscale ssh`, `az ssh`), or the words `compute ssh` (`gcloud compute ssh`); make such hosts SSH boxes. It must pass its input to the box and give it no terminal (`-i`, no `-t`), which the hub checks on each attempt. Keep secrets out of it (`-e KEY=value`): `ps` shows it; give them to the container (`docker run --env-file`). `[boxes.<name>] terminal_command` (optional, command boxes only, the same checks) is what `twr box login` and `twr box project --clone` run in your terminal, usually `command` with `-t` (`twr box add --command` writes it for `docker`, `podman`, `nerdctl` and `kubectl exec`); without it those two are refused. A change to either needs a hub restart.

### boxes.toml

`twr box add`, `twr box install`, `twr box remove`, `twr box project` and `twr box token --rotate` write `boxes.toml`, next to `config.toml`, never `config.toml` itself. It holds `[boxes.<name>]` tables only, token boxes among them (`twr box add --dial-in`): it is written with mode 0600, and the hub warns when other users can access it while it holds a token, and every command and hub reads it together with `config.toml`, as if its boxes were there. A box named in both files is an error. twr rewrites the file whole, keeping every table and key but not comments, and takes a lock (`boxes.toml.lock`) while it reads and writes it, so two commands at once don't lose a change. `twr box remove` also names the box in `boxes.removed`, next to it, so the hub forgets what the box's runner sent it; `twr box add` takes the name out again ([runners.md](runners.md#removing-a-box)). Leave that file to twr. `twr box project <box> <project>` writes a box's `[boxes.<box>.projects.<project>] repo` once it found the repository on the box, or cloned it there ([runners.md](runners.md#projects-on-a-box)), and `--remove` takes the entry out; you may also edit the file yourself, for example to add such entries. A box you configure by hand can just as well live in `config.toml` (`twr box project` then prints the lines to add there). A hub reads both files when it starts; `twr box add` adds a box to a running hub, `twr box project` has it read the box's projects again, `twr box token --rotate`, `--reload` and `twr box remove` have it take a token box's token from them again (or none), and any other change to a box needs a hub restart.

## Environment variables

| Variable | Effect |
|---|---|
| `TWR_HOME` | put the config, the data directory and the socket under this directory |
| `TWR_WORKSPACE` | the [workspace](workspaces.md) commands run in when `-w` doesn't say (default: `default`); a workspace's hub sets it for what it starts |
| `TWR_GATEWAY_AUTOSTART` | `off` keeps a starting hub from starting the phone gateway ([mobile.md](mobile.md#pairing-a-phone)); `twr phone off` does the same, saved |
| `TWR_RUNNER_TOKEN` | the runner's token when `twr runner` has no `--token-file` |
| `TWR_CLAUDE_BIN`, `TWR_CODEX_BIN`, `TWR_GROK_BIN` | the agent binary to run instead of `claude`, `codex` or `grok` on `PATH` (on a remote box, the login shell's `PATH` and then the runner's: [runners.md](runners.md#the-login-shells-path)) |
| `TWR_AGENT_PROBE` | `off` keeps the hub from checking its own box's agent CLIs: no `claude`, `codex` or `grok` runs for it, and `hub.info` reports the local box's agents as not reported (an empty list). Review loops then count every reviewer runtime as installed and logged in, not knowing (`loop.settings.get` says `probed: false`): no setting is refused or replaced for it, and a round whose CLI is missing fails as a failed run. Any other value, or none, leaves the check on. For tests and troubleshooting |
| `TWR_BOX_PROBE` | in a runner's environment (`twr runner`, an SSH box's daemon): `off` keeps it from asking your login shell for its `PATH` (the runtimes keep the runner's own) and from checking its agent CLIs (it reports none to the hub); a remote attach (`twr runner --exec`), `twr box login` and `twr box doctor`'s look at the box's agents then skip the login shell too, so they find the agent the runner does. Any other value, or none, leaves both on. For tests and troubleshooting |
| `TWR_SSH` | the ssh program the hub and `twr box` run for SSH boxes, instead of `ssh` on `PATH` (it gets the same arguments); not used for command boxes |
| `TWR_BOX_LAUNCHER` | on an SSH box, in the environment ssh commands get there: `setsid` makes the relay start the box daemon in a new session, never as a systemd user service or a launchd job; `launchd` makes it start the daemon as a launchd job in your GUI session and fail rather than start it any other way (an error off macOS; see [Mac boxes](runners.md#mac-boxes)). For tests and troubleshooting |
| `VISUAL`, `EDITOR` | the editor for `twr context edit` |
| `RUST_LOG` | the log filter of `twr hub` and `twr runner` (default `info`) and `twr mcp` (default `warn`), e.g. `debug` or `twr_hub=debug`. They log to stderr; a hub that `twr` starts in the background logs to `hub.log` in the data directory |

## Standing context

Per-project context lives in the repository, not in the config: `<repo>/.twr/context.md`. See [usage.md](usage.md#standing-context).
