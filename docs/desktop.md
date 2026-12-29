# Desktop application

The Electron application lives in `clients/`. It targets Apple Silicon macOS and x86_64
Linux, including an Arch package for Omarchy. It uses the same hub, workspaces, accounts,
permissions and history as the CLI. You can use both clients at once. Closing the window
does not stop the hub; active interactive terminal sessions ask before closing.

## Development

Use the repository's pinned Rust toolchain, a current Node 24 or 26, npm, and the platform's
normal C/C++ build tools (Xcode command-line tools on macOS; `base-devel` on Arch).

```sh
cargo build --locked -p twr-cli -p twr-app
cd clients
npm ci
npm run dev
```

`npm start` opens the last production UI build. `npm run build` type-checks TypeScript and
builds the host, isolated preload and React UI. The development host takes a matched CLI
and companion from `clients/bin`, `target/debug`, or `target/release`. An explicit
`TWR_DESKTOP_BINARY_DIR` is accepted only in development. Packaged builds always use the
three bundled executables (CLI, companion and mobile gateway). `TWR_HOME` remains useful for an independent test installation.

`npm run test:decision-feed` checks a phone's request card with the keyboard up, the
[decision feed](#the-decision-feed), open requests and landing over a test host.
`npm run test:conversation-scroll` checks reading position during delayed history loads,
scroll-relative user-message shortcuts, repeated keyboard jumps, short histories,
history paging (including responses during jump settlement), live updates, and thread
switches on desktop and phone layouts in a browser, using a disposable host. It needs
Playwright's Chromium or `TWR_CHROMIUM_PATH`.
Synthetic touch and momentum cases select the virtualizer's iOS path and verify deferred
prepend adjustments and shortcut selection while those adjustments are held. They do not
reproduce native WebKit or physical iOS scrolling.

The app recovers the login shell environment so that agents, git and developer tools are
found when launched from Finder or an Omarchy launcher. It preserves agent identity
markers. A desktop app launched by a twr agent cannot turn itself into a user client.
The window opens first: reading the login shell (at most 8 seconds, with no input, so an
rc file that prompts does not stall it) and staging the engines happen while it loads,
and the hub connection, CLI forms, terminals and other programs wait for them. A login
shell that fails or times out is recorded in the diagnostics log, and the app continues
with the environment it was launched with.

## Sidebar

The sidebar is a drawer over the conversation, closed when the app starts: the header's
**≡** or Ctrl/Cmd-B opens it (on a phone, the **More** tab). While it is open, focus stays in
it; Esc, Ctrl/Cmd-B, a click beside it or going somewhere from it (a thread, an
orchestrator, a page of Manage, Settings) closes it, and focus goes back to what opened it.
It never opens by itself: the conversation, its [threads](#threads-and-attention-dock) and its
requests are what a window opens on. On a foldable's left pane it stays in place as a pane.

It lists every workspace of the hub by its name, as the TUI's does: the default
workspace first, each with
`⚠` (requests waiting on you) and `●` (threads at work) counts, or `○` when its hub isn't
running. Under each workspace are its **Orchestrator** and its threads. The current
workspace shows its full thread cards (with the focus filter and parked toggle). Other
workspaces list up to six threads that aren't parked, as their hub last reported them:
those waiting on you first, then failed, then working, the last row `+N more` when there
are more. While the sidebar shows, the app re-reads the other workspaces every 15 seconds,
all of them with one `twr ws list --json --detail`, which asks each running hub once; it
never starts a stopped hub to read it.

Choosing an orchestrator or a thread in another workspace switches to that workspace and
opens it there, with no separate switch. A single click opens a thread's conversation,
and `+N more` opens that workspace's grid. A workspace's name collapses or expands it, and
the app remembers that on this device. **New workspace** at the end of the list creates or
removes workspaces. New thread is in the header's **⋯** menu (and Ctrl/Cmd-N); the thread
grid is Ctrl/Cmd-G, and Needs you is the [attention dock](#threads-and-attention-dock)
expanded.

The app opens the workspace `TWR_WORKSPACE` names when it is set, else the one it showed
last while it still exists (by its id: not another workspace renamed into it since), else the default workspace (`twr ws default`), and with no
default workspace the first one listed, as a bare `twr` does. When the workspace it opens
can't be (it was removed, say), the sidebar still lists the others, to pick one; and, when
no workspace could be opened since the app started, to make a new one. Once one was open, a
failed switch to another still lists them, but making one waits until a workspace is
connected again. A renamed
workspace keeps everything the app saved of it: the app knows workspaces by the id their
hub reports, which a rename leaves.

Under the workspaces, **Manage** lists **Machines & accounts** (the hub's boxes and your
accounts; it needs `admin` on a paired device), **Activity** (jobs and usage), **Context &
memory**, **Trash** and **Decisions**. At the foot, **Commands** (Cmd/Ctrl-K) opens the
command palette and **Settings** the settings, Read aloud and Hub & storage among them.

Drag the sidebar's right edge to resize it (200 to 440 px, default 260, and at most
about a third of the window). Double-click the edge to reset it. With the edge focused,
Left/Right change it by 10 px (50 px with Shift) and Home/End jump to the limits. The width is saved with
the other layout settings (Settings › General › Layout & text) and restored on the next launch.

## The header

The window has one header row: **≡** (the [sidebar](#sidebar)), the workspace menu, who you
talk to, then the [usage gauge](#usage-limits), **Commands** (Cmd/Ctrl-K) and
**⋯**.

- **The workspace menu** shows the workspace's name and, beside it, `⚠` with how many
  requests wait on you there. It lists every workspace with its status (the current one
  checked) to switch to, and **Workspaces…** to create or remove them. Its accessible name
  also says how many wait in the other workspaces.
- **Who you talk to.** In the orchestrator's conversation: **Orchestrator · model**. In a
  thread's conversation (opened from its card, the grid, a mention or `/open`) the header
  takes the thread's colour, as a tint with its dot and name in its ink, and shows its
  runtime and model, **Show thread details** (its inspector) and **Orchestrator (Esc)**,
  which brings you back. On a page (Settings, Manage's pages, the grid) the same button
  goes back to the conversation.
- **⋯** holds **New thread**, **Thread details** (in a thread's conversation), **Show tool
  calls** and **Show reasoning** (each checked while on), **Export conversation**, **Model &
  runtime…** (which opens the message box's [model picker](#model-and-effort)), **Usage
  limits**, in a thread's conversation **Land on `<base>`…** (when its work
  [can land](#landing-a-thread)), **Rename…**, **Park…**, **Compact…** and **Move to
  trash…**, then **Search conversations**, **Thread grid** and **Open shell**. Each action
  has one place. The command palette also lists the grid, Needs you and the sidebar first,
  under View.

In a narrow window the header keeps its controls and drops their words (the live dot, the
model, the back button's word and the shortcut hints); on a phone, which has
[one screen](mobile.md#one-screen), it also drops the **≡**, **Commands** and the usage gauge
(the **⋯** opens the sidebar as a sheet, with this menu's actions at its top) and shows what
needs you as a badge.

## Threads and attention dock

**The thread strip** has a chip for each
thread of the workspace: its colour's dot, its name and a few words of what it is
doing (`needs you: permission`, `working`, `review round 2` with a `↻` while a loop runs on
it, `failed`). Each chip's accessible name says the same in words; the state is never
colour alone, and its icon only spins when motion is allowed. What waits on you comes
first, then what works, then what failed, then what finished in the last 30 minutes. Idle,
parked and long-finished threads fold into a `+N` chip that opens the sidebar's thread
list; while fewer than three chips would show, the most recently active of them fill the
row first. A click on a chip opens (or closes) that thread's drawer beside the
conversation ([below](#the-thread-drawer)). Choose **Open full** to talk to that thread.
Under Settings › General › Layout & text, **Thread strip** defaults to a rail on desktop
windows wider than 1100 px and a scrolling row elsewhere. You can keep the row or choose
the rail whenever the window is wider than 800 px.

**While you were away** shows a silent recap in the orchestrator conversation if thread
activity or requests changed while the app was hidden. After five minutes away it starts
folded, after 20 minutes it shows a summary, and after an hour it shows thread details.
The recap is a snapshot of the workspace on return. **Review** opens the pending requests
and **Peek** opens a thread's drawer. Dismissing the recap leaves requests open.
Turn it off in Settings › General › Layout & text.

**The attention dock**, between the conversation and the message box, shows every open
request of the workspace (the orchestrator's and every thread's, whichever conversation you
are in) one at a time: what blocks an agent first (a permission or a question), then the
hub's confirmations and loops' setup cards, then the rest, each the longest waiting first.
`‹ 1 of N ›` steps through them (also ← and → with the focus in the dock, outside a field).
**1** and **2** answer the request shown with its first and second option, from anywhere
outside a text field, a dialog or an open menu, and only once its options have been on
screen for 600 ms (the same guard as a click); stepping to another request starts that
guard again. The dock's expand button shows **Needs you**: every request of every
workspace as cards (see [Needs you across workspaces](#needs-you-across-workspaces)); Esc,
or the same button, folds it back, and opening a thread's conversation does too. With
nothing waiting the dock isn't there. A request's card takes at most part of the column and
the conversation above keeps a few lines. Its answers stay at the card's foot, always in
view, and only what is above them scrolls; when you need more of the
conversation to decide, **Minimize** (˅, beside the expand button) folds the dock to one
line: how many requests wait, "N new" for those that came since, and the newest's thread and
summary. Click the line to show the card again. The dock stays minimized for the window's
session, per hub and workspace (another page, workspace or hub and back finds it still
minimized), until every request it was minimized over is answered; what waits then shows in
full. A spoken approval
waiting for its confirmation always shows its card. On a phone, the **Needs you** tab is the same expanded
view.

**The voice dock** sits at the top right of the message box, just before the status.
After Upload come **Catch me up**, **What needs me**, hands-free, read aloud
and **Voice settings** (including **Spoken approvals**). The microphone sits just left of **Send**.
The header shows when voice is listening, thinking, speaking or waiting for confirmation.
See [voice.md](voice.md). A briefing shows in the
conversation as a block of its own, a row per thread that opens its drawer, until a new
orchestrator conversation starts (`/clear`, a reset or a switch) ([briefings](voice.md#briefings)). While a spoken approval waits, the attention dock shows its
request as **Confirm by voice**, with the read-back, the countdown, **Confirm allow** and
**Never mind**, and the next request as one line; a request the hub answers on screen only
carries a 🔒 **Screen only** badge ([confirming a spoken
answer](voice.md#confirming-a-spoken-answer)).

**A thread in the conversation.** A branch symbol and a name identify each thread's
reports and the sections about it in orchestrator replies. Click the report or **⤢**
to open its drawer. Links, controls and text selection still work inside the report.
When a thread has several replies in the loaded history, use the chevron beside its
name to move between them with **Previous** and **Next**. The latest report shows
the thread's current activity. Every user instruction scrolls with the conversation.
The shortcut above the transcript brings earlier instructions to the top in turn.

**To** switches the conversation and restores the draft for that destination, including
any attachments. An @mention in the orchestrator conversation leaves the recipient
unchanged. Press Escape to return from a thread to the orchestrator.

### The decision feed

The orchestrator's conversation shows three things at full size: what you said and its
replies, what needs you, and what finished. Every other update from the hub is activity (a
thread started, a loop began, a request was answered). Consecutive activity, whichever
threads it is about, folds into one quiet line such as **6 updates · api, web**; a single
update shows its own text on that line. Click the line, or press Enter with it focused, to
read each update with its time and thread, under any small-model summaries of them. An
open line stays open as updates join it and when you scroll away and back.

The hub decides which updates are activity (`event.activity`, or `event.routine` from an
older hub); the app never goes by their text. An update about a request that still waits on
you keeps its size until the request is answered, and one that says a thread failed or seems
hung keeps it for good.

What finished has a card of its own:

- **A landing**: the thread, the branch it landed on, how many commits and files, and the
  commit.
- **A request's ending**: how it ended (**Done**, **Done with open points** or
  **Dropped**), its summary, **Changed**, **Checked** and **Still open** (a list longer than
  six lines shows five and folds the rest), then a line per thread with what the hub found
  in git, its review, and any open risk marked as a warning.

In a thread's own conversation, a prompt the hub sent for a step of a loop is one line,
such as **Review loop · scope**; open it to read the whole prompt. In the orchestrator's, what
the hub tells it after an update is one too: **Hub update to the orchestrator**.

### Open requests

While something you asked for is still open, a strip above the orchestrator's conversation
shows its title and the status of each thread working on it. Click it to list the threads,
each a button that opens its drawer. Its **⋯** has **Drop request…**, which asks first:
twr then stops tracking the request, and its threads go on. Without an open request, or
with a hub that has none, there is no strip.

### Landing a thread

**Land on `<base>`…** is in the thread drawer, in its details and in the thread's **⋯** menu while the
thread is idle, has commits its base lacks, has nothing uncommitted and its base is a local
branch. It asks the hub to merge them (`thread.land`), which raises a request in the
attention dock: **Land api on main?**, with the branch and its base, how many commits, files
and lines, any open risk its last review left, and the newest five commits (**and N more**
shows the others the hub listed, at most 20). Nothing is merged before you choose **Land**;
**Cancel** leaves everything as it is.

When the hub can't land it, then or as you answer, a dialog shows the hub's reason, and
**Send to thread** puts that sentence in the thread's message box for you to send. Once
landed, the thread's card says **landed on main** and offers no review, until it has new
commits or changes.

### The thread drawer

A thread's drawer, beside the conversation (a sheet from the bottom on a phone or a window
narrower than 640 px), shows the thread while you stay in the orchestrator's conversation.
Its header has the thread's colour, name, state and branch, **⤢** (open its whole
conversation) and **✕**. Two tabs:

- **Transcript**: the end of the thread's conversation, kept up to date (every 2 s while it
  works, every 10 s otherwise). Queued messages appear here for reference. Choose
  **Open full · Message** to type, take back a queued message or send it immediately. **Review loop** (when no loop runs on it), **Land on `<base>`…** (when its work [can land](#landing-a-thread)) and **Attach** are also available.
- **Details & loops**: what the inspector showed: runtime, mode, model, git, its loops, its
  requests and its actions.

Drag the drawer's left edge (the grip halfway down it) to make it wider or narrower: from
280 px to as wide as the window allows while the conversation keeps 360 px (a pinned thread
rail keeps its own width too; the drawer never gets narrower than 280 px, so in a window
just over 1100 px with a wide sidebar and a pinned rail the conversation can have less); where the drawer lies over the conversation, in a window
from 801 to 1100 px wide, up to nine tenths of the window. In a window 800 px wide or less
it can't be resized. Double-click the edge to reset it to 320 px.
With the edge focused, Left/Right change it by 10 px (50 px with Shift) and Home/End jump to
the limits. The width is saved per device with the other layout settings, and a window made
narrower takes it in without hiding the conversation.

Esc (outside a field with text) or ✕ closes it, and focus goes back to what opened it: the
thread chip or the box's ⤢, in the orchestrator's conversation too. **Show thread details**
in a thread's own conversation opens the same drawer on Details & loops, without the tabs.

## Workflows and CLI coverage

The orchestrator conversation is primary. Selecting a thread opens its conversation, under
the [header](#the-header) in its colour; **Show thread details** toggles its inspector.

The composer always names its destination; **Back to orchestrator** in the header (or Esc
outside a field) returns to the orchestrator. Mentions reference threads
without changing it. Enter sends, Shift-Enter inserts a line, `/` offers commands, and `//`
sends a literal slash. The hints under the box show while it is empty. A message that
starts with `!` runs a shell command (in the thread's worktree, or the workspace's folder),
`!!` also shares its output, and `!!!` sends the line as a message; while the box starts
with `!` the hints say so. Start it with `\!` to send a message that begins with `!`, as in
the TUI. A message you take back from the queue, move back from the device's saved
messages, put back after an orchestrator switch, or take as a suggestion comes back
escaped this way when it starts the box, so Send sends it as a message again, never as a
command. After text already in the box it comes back unescaped, as it was sent: Send reads
`//` and `\!` only at the start of the box. When the box already holds a `/` command or a
`!` line, that line is escaped too, so Send sends both as one message rather than running
the command and clearing the text that came back.

The app's notices share one strip under the header and show one at a time, the most
pressing first: the connection (connecting, or why it dropped, with **Reconnect**, and
what this device saved meanwhile), offline, a hub running another engine than the
app's (**Stop hub…**, and **Stop all hubs…** when other workspaces' hubs do too), the
first-use notice for small-model suggestions and summaries (one line with **Continue** and
**Turn both off**; **Details** says what is sent, to whom and how often, and nothing is
sent before you choose), an update (**Restart to update**, **Download**,
**Dismiss**), a problem with this device's encrypted storage (such as no unlocked keyring
on Linux), then assistance errors. **+N** shows the others under it; dismissing the one shown
brings up the next.

A hub keeps the engine it started with when the app is upgraded. The app compares each
running workspace's hub with the engine it bundles: by version, and for the same version by
build (the `build` of `hub.info`, the first 16 hex digits of the engine's SHA-256; `twr ws
list --json` reports both for every running hub, so no extra connection is opened), so a
package rebuilt from a later commit with the same version is noticed too. The notice says
which: "this hub still runs 0.5.2", or "a different build of twr 0.6.0 (463a2ed0) than this
hub runs (85ab7b43)", and names the other workspaces whose hubs differ. **Stop hub…** stops
this workspace's hub, and **Stop all hubs…** opens `twr hub stop --all`; reconnect to start
the app's engine. A hub too old to report its build is compared by version alone.

Above the history, the orchestrator and each thread's conversation show the first line
of your preceding message, on desktop and phone, in a row of its own as wide as the
conversation's text column (it never covers the history; a line scrolled up to the
history's top edge fades out under it). At the bottom, this is your latest
message. While browsing, it is the last user message whose start lies above the history
viewport's top edge, with a 1 CSS pixel tolerance. Reaching or passing its start while
scrolling upward changes the shortcut to the previous user message. Scrolling downward
updates it in the other direction.
The clickable link fits its displayed contents; the empty remainder of the row is not
clickable. Long previews truncate within the conversation width as the window narrows.

Click the shortcut (or focus it and press Enter or Space) to jump and focus that message,
with a visible keyboard focus outline. Each activation steps backward, even if a short
history prevents the destination from aligning at the top. Manual scrolling resumes
selection from the reading position; **Jump to latest** resumes bottom-follow. At the
earliest boundary, the shortcut says **No earlier messages from you** and does nothing.
It stays focusable while loading and at that boundary so changing its target does not
discard keyboard focus. Scrolling and background loads never transfer focus.

While the orchestrator, or the thread whose conversation you have open, works, the
conversation shows the TUI's working cursor ([What is working](tui.md#what-is-working)): a
`_` in the accent color that breathes up to a block and back, at the end of a reply that
is streaming in, or under the last message at the text column's left edge (beside **Show
full message** while a long reply is collapsed). It appears as you send, before the hub has started the turn or the first
text arrives, stays while the turn or its background tasks run, and goes when the turn ends
or the thread waits on you for a permission or an answer. It shows only while the
conversation is at its bottom and takes no room, so it never moves what you read. It is
never copied with the text or read out. With reduced motion, or `[tui] animate = false`
([configuration](configuration.md)), it stays a still `_`.

Recent history and live updates appear first. Older turns, including all their pages,
load in the background when the predecessor is not yet known, skipping automatic turns.
If an older page fails, recent history stays available and **Load earlier turn** retries
it. Offline lookup uses history already saved on this device and asks you to connect
when older history is needed. Thread switches reset the shortcut and ignore delayed
results from the previous conversation.

Loading older turns keeps the message you are reading at the same position, including
when you scroll while a background or manual history request is pending.
History arriving during a shortcut jump also preserves the message you clicked as its
destination.

Approval cards render requests literally, including command punctuation and paths. Every
answer names the exact displayed request revision. Requests with unavailable full payloads
cannot be answered from a preview. As in the TUI, a request's buttons and number keys answer
only once its options have been on screen for 600 ms: from when the card appears, scrolls
into view or the window is shown again, and from zero for a request raised again. Answers
too many to show at once (long ones on a phone with its keyboard up) count each by itself, as
they scroll into view. Until then
they show dimmed and a click or key does nothing, so the second click of a double click, or a
key pressed as one card replaces another, can't answer the request that slid into place.
A delete card, headed **Confirm deletion**, says it in short: the question (**Delete 5
threads?**), a line per thread with what deleting it loses that nothing else keeps (**2
unpushed commits**, **3 uncommitted files**; the threads that lose nothing share one line),
and what goes for good (build output, deleted rather than moved to the trash) and for how
long the trash keeps the rest. **Details** opens the hub's whole text, with every worktree
path, size and branch. A card from a hub that does not give it in short shows the whole text.
In a conversation, its requests take at most about a third of its height and scroll in their
own area, above the history and never over it, so the composer stays in view; while a request goes on below that area's edge
(its buttons, in a short window), the edge fades out, and Tab brings each button into view.
After an answer is accepted the card shows **Sent** and its buttons stay disabled until it
goes away. Answers need a live connection to the hub. Orchestrator messages use `say` with
the displayed control position, matching the TUI's relay semantics.

Links in messages name their full address on hover. Web and email links open in the
system browser at once, unless their text names another host or address than the one they
open, or they use plain `http:`: those first show the full address and ask. So does every
terminal hyperlink (OSC 8) whose text differs from its address, since a program sets the
two separately. A link to a path or another scheme (`[App.tsx](src/App.tsx:42)`) shows
as code with a copy button instead of a link that does nothing.

| CLI capability | Desktop workflow |
| --- | --- |
| Conversations, send, orchestrator selection/reset | Conversation, explicit destination, orchestrator actions |
| New/list/show, mode/model/runtime/account, rename | New-thread form, sidebar/grid, inspector and typed action forms; the inspector's **Permission mode** is a dropdown of the modes in words that changes the mode at once (narrowed to the safe ones without `admin`; with it, the runtime's own modes too, such as Codex's `on-request`), shown as text for the orchestrator, whose mode the hub fixes, and its **Model** has **Change…**; model and effort are pickers of the runtime's known models and efforts, with the runtime's default first and a custom model id last |
| Stop, park/resume, compact, trim, delete | The inspector shows **Stop…** while a thread works or **Resume…** when it is parked, with **Pin** and **Rename…**; **More** holds **Park…** (stop it and free its worktree; keep the branch), **Trim…** (delete its build output), **Compact…** (summarize its context to free space) and **Move to trash…**; deletion uses the hub's confirmation card |
| Attention and responses | Needs you and inline request cards; revision-bound answers and notes |
| Loops (`twr loop`, `/review`, `/implement`, `/loop`, `twr thread new --loop implement`) | The inspector's Loops section, Run as loop beside Send, the Review once and Review loop buttons on a finished turn with changes, the New thread form's switch, the loop chip on a thread's sidebar card, the setup card and Settings › Loops ([Loops](#loops)) |
| Message queues and dependencies | Queue with take-back/send-now, send-after and cancel-held-message forms |
| Attach, PTY fallback, arbitrary shell | Embedded xterm.js terminals using the matching real CLI or login shell |
| Account list/check/add/login/remove/native naming | Machines & accounts page, typed actions and generated interactive forms |
| Boxes, SSH/container/dial-in setup, login, projects, tokens | Machines & accounts page (each machine's **Diagnose** and **Sign in**, the rest in its **⋯** menu) and generated interactive CLI forms |
| Jobs, slots, timeouts, output and cancellation | Activity page's jobs table, launch form, live log and cancellation actions |
| Usage and grouping/time windows | Usage limits (`/usage` above the message box, the header's gauge, the Activity page's usage) and typed reporting form; CLI forms retain duration flags |
| Next-message suggestions, routine summaries | Shared hub small-model calls (`suggest.next`, `summary.thread`), first-use disclosure, the suggestion as the empty message box's placeholder taken with Tab or → (tap it on a phone), expandable routine updates |
| Context and memory | Revision-aware editors, note cards and standing-context editor |
| Speech, remote sessions, speaker controls | Settings › Voice (each speaker's own controls) and embedded CLI forms |
| Workspaces | Sidebar workspace tree (every workspace, its threads nested), creation and removal forms |
| Trash list/restore/purge | Trash table and preview-first purge form |
| Log statistics/archive/checkpoints, info, events/control | Settings › Advanced › Hub & storage, diagnostics and generated CLI forms |
| Runner provisioning and terminal setup | Advanced CLI forms; runner commands do not receive workspace flags |
| Update | App-level release check and platform installer; the CLI never overwrites the app's engine |

The app's own forms (New thread, Change permission mode, Run a job and the rest) ask with
dropdowns wherever the hub knows the values: threads by name and status, installed runtimes,
boxes (local first), the chosen runtime's accounts, permission modes in words (only the
narrow ones on a device without admin), jobs, trash items, watches, paired devices, memory
notes, held messages, device access levels and usage periods. A list the hub can't give
(an older hub, a device not allowed to read it) leaves a text box. The runtime, account and
(with admin) permission mode lists end with **Other…**, which turns the list into a text box
for what it doesn't name: a one-off `acp:<command>` runtime, an account pool or pattern
(`work-a,work-b`, `work-*`), a runtime's own mode id; a button beside the box goes back to
the list, and a value the list lacks opens as typed text. With admin, the mode list also
names the thread's runtime's own modes (Codex's `untrusted`, `on-request`, `never`,
`danger-full-access` and `yolo`). A form opened from a thread (the inspector's buttons, its
**⋯** or **More** menu, a slash command naming one) is for that thread: it says **For
<thread>** under its title instead of asking. From the command palette, or a slash command
that names no thread, the form asks, with the conversation's thread chosen first. Less common fields wait under **More options**, which opens by
itself when one of them holds a value or an error names one; New thread shows Project,
Name, First prompt and Run as an implementation loop, and keeps the runtime, box, model,
effort, permission mode, account, aliases, base, checkout and the folder relative project
paths resolve from under it. Common results read as a sentence or a small table (the thread
made, with Open; a mode or model change; a rename, park, resume, stop, compaction or trim;
accounts and their logins; storage sizes; usage; a box's agents and projects; an update
check, with its download or Restart to update; a memory note's text), with the data itself
under **Details**; anything else shows as data.

The command palette (**Commands**, Cmd/Ctrl-K) lists the app's actions. The CLI's own
commands show when the search names one, or all of them with **Show CLI commands** on; an
action that asks for an id another screen shows (an event, a device, a job) also shows only
when searched, and update checks are Settings'. The palette discovers the CLI's commands,
arguments and options from the **bundled binary's own help**, including clap's multiline help. Arguments are preflighted with the bundled CLI’s actual clap parser before a terminal
opens; invalid arguments leave the form intact. CLI forms show their working directory,
and project paths in the New form use its explicit working directory. It generates forms rather than asking you to
construct a command line. Interactive operations run in embedded terminals, so login,
SSH host-key prompts, editors and confirmations behave as in the CLI. Message fields keep
quotes/newlines literally; command argument fields support grouping without shell expansion.
Automatic `--yes` flags and agent-only MCP entry points are deliberately not offered.
Global socket/workspace overrides cannot escape the selected workspace; subprocess arguments
after `--` remain literal. Every other user command and option remains discoverable.

The Manage pages are **Machines & accounts** (accounts, then the machines your agents work
on), **Activity** (jobs, then subscription usage), **Context & memory** and **Trash**. A row
or card carries its own actions (Restore, Sign in, Diagnose…); the buttons above a list are
only for what isn't on a row.

Settings is in tabs, and opens on the one used last on this device: **General** (appearance,
layout and text, accessibility, and on the desktop the application and its updates),
**Agents** (the orchestrator, and **New thread defaults**), **Loops**, **Voice** (this
device's read-aloud voice, on a computer **Hands-free › Listen while speaking**
(`[voice] listen_while_speaking`), and the speakers connected to the hub, each with its own
pause, resume, skip and stop, **Read new messages** and reading speed) and **Advanced** (offline
history, diagnostics, **Hub & storage**, the config file and the effective configuration).
Arrow keys move between the tabs. A device without admin access sees General, Loops, Voice
(its own voice only) and Advanced (its own offline history); one with operate access also
sees Agents, with only the orchestrator's model and effort, which it changes in place. New thread defaults are
switches and lists of the values the config takes, in words: each saves as you change it and
says **Saved** (changes made quickly save one at a time, the last one winning, and the file
is read again once they end); a hub setting adds that it applies after the hub restarts. The rarer ones
(log retention and archiving, the background timeout, waking a thread after its background
work) are under **Advanced**, and Codex's choice for commands its sandbox blocks shows only
when Codex is installed. On the desktop, **Project folders** lists where New thread looks
for a project you give by name (`project_roots`; the built-in folders until you change it),
with **Add folder…** and a remove button per folder; a list spread over several lines in the
file is left to edit by hand. **Edit config file…** unfolds the complete TOML editor. Writes
reuse the TUI's comment-preserving, locked, crash-recoverable writer. Full-text saves check
the text's hash and the merged `boxes.toml`, so an unseen change is not overwritten. Unsaved
editor drafts stay in memory across navigation, not in browser storage. Closing/reloading
asks before discarding them. Hub settings require a deliberate hub restart. Suggestions and
summaries share `[tui]` preferences with the CLI and apply immediately on revisiting the
conversation. Before the
first provider call, an in-app notice explains the exact text sent, models, providers and
that calls count toward your plan's usage; it names no price. As in the TUI, a suggestion
shows greyed as the empty message box's placeholder: `Tab` or `→` puts it in the box (once
it has been on screen 300 ms, so a key pressed as it appears isn't taken for it), typing
types over it, and it is sent only when you press Enter. Only visible routine-update groups receive summaries; permission/question
updates remain visible and summaries are bound to their conversation and covered update.
In the orchestrator's conversation, an update the hub wrote about one thread carries the
same thread label as the orchestrator's own `<thread>` sections. The hub identifies the
thread by id (`about_thread`). An update about a thread this client doesn't list appears
without a label. What folds and what keeps its size is in
[the decision feed](#the-decision-feed).

Settings › Agents › Orchestrator shows the orchestrator's runtime, model and effort as
lists. On the runtime it runs, **Apply** changes the model and effort in place, as the
[model picker](#model-and-effort) does (`thread.set_model` on its thread with what changed,
on the account and agent it runs). Another runtime is a new orchestrator session, so the
button says **Switch…** and opens the palette's **Switch orchestrator** form with your
choice, which switches with a handoff summary (`orchestrator.use`) and offers back the
messages the switch dropped. **Fresh conversation…** starts over, and **Start with
the hub** is `[orchestrator] autostart`. It also sets the orchestrator's [access](orchestrator.md#full-access)
(`orchestrator.access`): **Limited** or **Full**, each described in one line. Full asks
first, in words, what it gives up; Limited doesn't. The answer says when it applies (at
once, when the orchestrator's current turn ends, or at its next start) and warns when
`config.toml` couldn't be updated, so the level lasts only until the hub restarts. The
palette's **Orchestrator access** does the same. A hub too old to report the level shows
neither, and on a phone the choice needs a device with admin access. The orchestrator's
conversation shows each change of a setting made through the hub as a line, as the TUI does.

Right-click offers Cut, Copy, Paste and Select All in text fields, Copy for selected text,
and Copy Link Address on a link (links are copied, not opened).
macOS uses Command shortcuts; Linux uses Control. Terminal keys pass to the terminal,
including Ctrl-K/Ctrl-W. Outside terminals:

| Key | Does |
| --- | --- |
| Ctrl/Cmd-K | the command palette |
| Ctrl/Cmd-B | open or close the sidebar drawer |
| Ctrl/Cmd-G | the thread grid, or back from it |
| Ctrl/Cmd-N | New thread |
| Ctrl/Cmd-F | search saved conversations |
| Cmd-Shift-F (macOS), Ctrl-Shift-F (Linux) | the focus filter (normal text-editing Control keys are kept) |
| Ctrl/Cmd-, | Settings |
| 1, 2 | answer the attention dock's request with its first or second option (outside fields, dialogs and menus, 600 ms after it showed) |
| ←, → | the dock's previous or next request (focus in the dock) |
| Esc | close what is open (a menu, the sidebar, the usage popover); else fold Needs you back into the dock, close the thread drawer (focus back on what opened it), and go back to the orchestrator from a thread's conversation or a page |
| Cmd-Shift-Space (macOS), Ctrl-Shift-Space (Linux) | dictate into the message box ([voice](voice.md)) |
| Cmd-Shift-L (macOS), Ctrl-Shift-L (Linux) | start or stop hands-free conversation |
| Space | while a reply is read aloud, Quiet (outside fields and controls) |

A phone has [one screen](mobile.md#one-screen), the conversation: Needs you is the header's
badge and the attention dock, threads are the thread strip, and the **⋯** opens the sidebar
(with every manager page) as a sheet. In short windows, expanding a terminal
temporarily gives it the main area. Dark is the default. Light and System are available in Appearance; System follows
the selected Omarchy theme on Linux. In every theme, every control's edge and state reads
at 3:1 against what is beside it: the edges of fields, search boxes, the message field,
checkboxes and switches; a slider's track and thumb; a checkbox's check; the selected
segment, tab, thread card and list item; a pressed toggle; and the focus ring. The app draws
checkboxes, switches and sliders itself for this, the same in every engine. Lines that only
separate or frame content (dividers, card and dialog outlines) stay light. On Omarchy the app
reads the theme's `colors.toml` (its `background`, `foreground`, `accent`, `selection`,
`red`, `yellow` and `mode`) from `~/.local/state/omarchy/current/theme`, where Omarchy 4
keeps it, or from `~/.config/omarchy/current/theme` on an older Omarchy, and derives every
colour it draws from them. It checks the file every 5 seconds and follows a theme switch
without a restart; the moment in a switch when `omarchy-theme-set` has removed the old theme
and not yet moved the new one in is not taken for "no theme". Text in every colour reads at
4.5:1 on every background it sits on, and the controls at 3:1 as above: a colour that
already does is used exactly as the theme gives it, and one that does not keeps its hue and
moves its lightness only as far as it takes. Thread names in their own colour get an ink
for the theme's surfaces the same way. A theme without a valid `background` and
`foreground` leaves the app's own colours in place. Disabled controls are dimmed below
these ratios, which WCAG allows for inactive controls. Native menus and window backgrounds follow
the client preference, which is restored on the next launch. On Linux the menu bar is the
exception: Electron draws it from the GTK theme the app started with, whatever the
preference or the Omarchy theme, so under the default GTK theme it stays light over a dark
theme.

The message field grows with what you write, wrapped lines included, at every text size,
up to 240 px or 40% of the window, then scrolls inside. In a window with less room than
that (a short one at a large text size, or with a notice above the conversation) it stops
where the composer still fits, so Send and Upload, and the voice dock's microphone above it, stay in view. It shrinks
again when the text is deleted or sent.

Files you attach with the paperclip show inside the message box, above the text: an image as
a 64-pixel tile, any other file as a chip with its name and size, each with a ✕ that cancels
or removes it. No path shows, and nothing is written into the draft: the message names the
conversation's uploaded files (`Uploaded file: <name>` and the path) as it is sent, and a sent
message shows them as chips with the name only. Send waits, disabled and saying why, while a
file is still uploading. Uploaded files are saved with the draft, so they are still attached
after a restart. See [thread attachments](attachments.md).

Drafts are saved on this device a moment (350 ms) after you stop typing; a file is saved as
soon as it is uploaded, removed or put back. Closing the window or quitting saves what is still
waiting first: the window waits for that save, up to 2 seconds, before it closes. The phone
app saves it as it goes to the background.

### Model and effort

The message box's footer row shows, at its right before Send, what its
destination runs: the orchestrator, or the thread you opened. It names the runtime by a
short mark (`Cl` Claude Code, `Cx` Codex, `Gk` Grok Build), the model (the one the runtime
reports it runs, else the one you asked for, else **Default**) and the reasoning effort
(**High**, or **Default**). The command hints beside it shorten, then hide, as the window
narrows. Click it, press Ctrl+Shift+M (⌘+Shift+M on a Mac), or choose **Model & runtime…**
in the conversation's **⋯** menu or **Change…** by the inspector's Model (for the
conversation shown), to open the picker above the message box:

- On the left, the runtimes twr lists models for (Claude Code, Codex, Grok Build), the
  current one checked. A thread on another runtime, such as an ACP agent, lists its own
  first. For the orchestrator, a runtime whose program the hub doesn't find says **not
  installed** under its name (`orchestrator.show` `installed`, read as the picker opens).
- In the middle, **Search models…**, then the highlighted runtime's models with a few words
  on each, the current one checked: **Default** (the runtime's own), the models twr knows,
  and **Custom model id…**, where you type an id and press Enter or **Use**. The row then
  shows the id, chosen, and opens again with it.
- On the right, **Effort** with the model it is for, and a row for each effort the runtime
  takes, after **Default**.

The focus starts in the search. ↑ and ↓ move, Enter picks a model, and the focus moves on
to the efforts with the popup still open; Enter or a click on an effort applies both at
once. ← and → move between the columns, ← from an empty search to the runtimes. In the
models the focus stays in the search, the highlighted model its active row; in the runtimes
and the efforts it is on the highlighted row, so a screen reader says each one, and Tab
reaches each column at its highlighted row. Typing on a runtime or an effort goes on in the
search. **Done**
applies what is picked so far, an id typed in the custom field included, as an effort picked
while the field is open does; with the field empty, the picker stays open and asks you to type
an id or pick a model. A long list scrolls to keep the highlighted row in view, in
every column. Esc or **Cancel** closes the picker with nothing changed and
puts the focus back in the message box; so does a click outside, or the focus leaving it
(Tab past **Done**), leaving the focus where you clicked or tabbed. Esc works wherever the focus is in the picker, **Done** and **Cancel** too. The
popup opens above the message box, as tall as the room there within the conversation
column; with a tall draft in a short window that room is too small, and it opens over the
message box instead. On a
`pty` thread there is no search: the focus starts on its runtime in the rail and follows the
highlight, so ↑, ↓ and Enter pick another runtime. In a narrow window the columns narrow
to fit the message box and each scrolls its own rows. On a phone the picker is a sheet
at the bottom of the screen, its columns stacked at their full height, which the sheet
scrolls through, every row a full-size touch target.

Only what changed is sent. For a thread on its own runtime that is `thread.set_model` with
the model, the effort, or both; picking the runtime's default sends `default`. Another
runtime moves the thread, so the app asks first: its next message starts a new session of
that runtime with a handoff, or, back on a runtime the thread left a session of, resumes that
session ([Moving a thread back](runtimes.md#moving-a-thread-back)). A model or effort you
pick is sent, **Default** as `default`; one you leave as it is (**Done** before picking it)
is left out, so a resumed session goes on with the one it had there, and a new one starts
with the runtime's default. `default` for a setting the runtime keeps on resume starts a new
session instead. The question says which of these can happen. A `pty` thread runs its own command line, so the picker offers
it only another runtime. The orchestrator on its own runtime changes the same way, at once:
`thread.set_model` on its thread with what changed, and its runtime restarts on its session
with them, after its turn when it is busy, with no handoff
([orchestrator.md](orchestrator.md#changing-the-orchestrators-model-and-effort)). Nothing
names its account or agent, so it stays on the login and ACP agent it runs. Another runtime
is a switch (`orchestrator.use`), a new orchestrator session with a handoff, so the app asks
first: **Switch with summary** first asks the current orchestrator for its own summary,
**Switch without summary** hands over only what the log shows
([orchestrator.md](orchestrator.md#switching-the-orchestrator)). To a runtime that isn't
installed, the question says the new orchestrator can't start until it is. After a switch,
the hub's warning and a start that failed (`warning`, `start_error`) show as a notice, as
does a thread move's warning. A switch drops the messages
queued for the orchestrator, so with messages waiting the question says how many. When the
switch dropped some, the app says so, and when some were yours it offers **Put back**: they
return to the orchestrator's message box, their files as attachments, to send to the new
orchestrator. A switch gives back at most 4 MiB of them; the app says how many more of yours
it dropped that can't be put back.

What you pick is planned against what runs as the picker opens. If that changes underneath
it (another client switches the orchestrator, sets or moves the thread, or deletes it), the
picker closes and the screen reader is told why; open it again to pick from what runs now. A
confirmation it asked is taken back the same way, and one answered anyway changes nothing and
says to pick again. So is a choice whose confirmation the picker hasn't asked yet, or has,
when the picker goes away first: you leave the conversation, or open another workspace. The
app's calls go to the workspace that is open, so nothing it asked for another one is sent.

While the change is under way the button shows a spinner; a refusal from the hub shows as
any other error. The button is disabled while the hub is disconnected and on a device
without the `operate` scope, and hidden while the conversation has no destination. Switching
the orchestrator and moving a thread to another runtime need the `admin` scope, so on a paired
device without it the picker lists the other runtimes greyed out, the orchestrator's and a
thread's alike: picking one says it needs a device with admin access, while the models and
efforts of the runtime it runs still change, the orchestrator's too. The desktop
app on its own hub has every scope. A change
made elsewhere (by the orchestrator, `twr model`, the TUI) shows as soon as the thread list
updates. The command palette's **Change model, runtime or account** and **Switch
orchestrator** forms still work, and are where accounts are chosen; **Switch orchestrator**
has a reasoning effort field too. Before the first orchestrator, **As configured** leaves it to `[orchestrator] effort` and **Runtime default** is the runtime's own; once one runs, the configured effort no longer applies, and the unset choice is **Runtime default**. An effort the runtime chosen there doesn't take is cleared, so the form never sends one you can't see.

### Usage limits

How much of each subscription window is left, per runtime and account, as the TUI's status
bar shows it ([where the numbers come from](runtimes.md#subscription-usage)). Each window is a
row: its name (`5-hour`, `Weekly`, `Monthly`) and the share left, a bar filled to that share,
and when it resets (`resets in 2h`; the local time is in its tooltip). A thin tick on the bar
marks even pace, the share of the window's time still to run, where the share left would be
if you spent it evenly; it shows only for a window whose length and reset time the runtime
reports. The bar turns amber at 25% left or less and red at 10% or less. Data 10 minutes old
or more is dimmed and says its age (`as of 12m ago`). A runtime with several accounts names
each as threads do (`Claude:work`; a native login that shares its name with a named account
says `(native login)`). With no window to show (no session has reported one yet, or every one reported has reset, which `usage.get` leaves out), it says there are no current limits.

- **`/usage`** in the message box opens the limits in a panel above it. Close it with its ✕
  or Escape. In a short window the panel gives way before the message box: it shrinks and
  its rows scroll inside it, so Send stays on screen. On a phone with very little height
  left (300 points or less, the keyboard open) it steps aside while you type and comes back
  when the keyboard closes.
- **The gauge** in the header, beside read aloud, opens them in a popover under the
  header's right edge, kept inside the window however narrow it is. Escape (in the popover
  or on the gauge), a click outside it or the focus leaving it closes it. **Usage limits**
  in the header's **⋯** menu opens the panel.
- **The Activity page** (Manage › Activity) shows them in full in its Usage section, with
  the usage by thread, project or runtime. The panel and the popover link to it.

Resets, countdowns and the pace tick go by the hub's clock (`usage.get` says what time it is
there), so a device whose clock is off still shows the windows that haven't reset. The clock
goes on from the hub's last answer, also while reading it again fails: the countdowns move
and a window that resets meanwhile goes. The panel
and the popover read `usage.get` when they open, again when the hub's live view
says an account's usage changed (an agent reported new numbers), and once a minute while they
are open; never while closed.

### Loops

A review loop has a reviewer model check a thread's changes round by round while the thread
fixes what holds up. An implementation loop gives a thread a task: it plans it, implements it,
the same review runs on its work, and the loop commits it at the end ([the
design](design/loops.md)). The app starts and follows both kinds in threads on the hub's own
machine.

- **Run as loop.** When you talk to a thread, a **Run as loop** switch sits beside Send (a
  `↻` button on a phone). With it on, Send (**Start implementation loop**) makes what you
  wrote the task of an implementation loop, and the switch turns off once the hub takes the
  loop (it stays on, with your task, when the start fails). Sent with nothing written, it
  asks first, since the task is then what your conversation with the thread already
  settled. It needs a live connection, like every loop action: without one, or on a
  read-only device, the switch can't be turned on and says why, and nothing is saved for
  later. Turned on before the connection (or the thread's box) went away, it stays on and
  Send waits, saying why, until a loop can start: the task never goes out, or to the
  outbox, as an ordinary message unless you turn the switch off. Opening another
  conversation turns it off.
- **Start one.** Select a thread: its inspector has a **Loops** section with **Review
  loop**, **Review once** (a [single review pass](usage.md#a-single-review-pass): one review,
  the thread's triage, the report) and **Implementation loop…** (which asks for the task,
  empty meaning what the conversation settled), a line under them saying what each does and,
  under that, the settings a loop would run on (profile,
  implementer, reviewer, and whether they are this project's) or `first run: you will be
  asked to choose models`, with **Change…**. When a thread's turn ends with changes in its worktree (files not committed, or
  commits ahead of its base) and no loop has reviewed them, its sidebar card and its
  conversation also show **Review once** and **Review loop** buttons (the grid's tiles do too in a narrow window such as a phone's, where the grid is
  the thread list).
  `[loops] offer_review = false` turns those buttons off, and it hides while the thread's setup
  card is open and on a thread someone stopped (send it a message first; a thread stopped
  only because the hub shut down keeps the button). `/review` in the composer does the same for the thread you talk to or have
  selected, and takes the CLI's options (`--setup`, `--once`, `--scope`, `--profile`, `--reviewer`,
  `--implementer`, `--workers`, `--commit`). `/implement` starts an implementation loop with
  the same rule as the terminal UI: in a thread's conversation every word is the task;
  elsewhere a first word that names a thread is the thread, else the selected one, and the
  rest is the task (`--setup`, `--profile`, `--reviewer`, `--implementer`, `--workers`,
  `--commit`, `--plan-check`; after `--` every word is the task's). `/loop` only controls a
  running loop and opens the settings; `/loop implement` says to use `/implement` or
  `/review`.
- **A new thread with a loop.** The New thread form has a **First prompt** and, under it, a
  **Run as an implementation loop** switch with the settings line and **Change…**. On, the
  first prompt is the loop's task, and required (**Show the loop's setup card first** asks
  for the card even with saved settings); off, the first prompt is sent to the thread once
  it exists. `/new <project> --implement <task>` opens the form with the switch on.
- **The setup card.** The first loop of either kind, a loop you ask to check
  (`/review --setup`, `/implement --setup`), or one whose saved settings no longer hold,
  raises a setup card instead of starting. It shows in the attention dock (and Needs you)
  and in the thread's inspector, ordered with questions, titled for its kind
  (**Implementation loop setup**). It lists what the loop would run on (an implementation
  loop's card adds its plan check and commit rows; there is no Workers row when the
  implementer's runtime runs no subagents), the hub's warnings, and anything to change
  first. An implementation loop's card holds its task, whole, in a box that scrolls
  inside the card; the files the task names show there as chips with their names only.
  **Start and save** starts the loop and saves its settings; it waits while
  the card lists something to change first. **Change…** opens the settings editor on the
  card; saving there raises the card again with the new values. A card that holds a task has
  **Run without a loop**, which sends the task to the thread as an ordinary message and
  saves nothing. **Cancel** starts and saves nothing (a held task is dropped). Every answer
  applies to the revision shown, under the same 600 ms rule as other requests. The card has
  no Dismiss. On a phone it opens as a sheet.
- **While it runs.** The thread's sidebar card (and in a narrow window its grid tile) shows the hub's loop badge and line
  (`REVIEW LOOP high · ladder m3 · ledger 2`, `IMPLEMENT LOOP high · plan`, wrapping on a
  narrow card rather than cut);
  a click on it opens the inspector at its Loops section. There you see every phase with
  the current one marked (and a plan check, sweep or verification the loop passed over as
  skipped), what it runs on and whose settings they are, each round's findings and
  new-class count (the round whose review still runs reads `under review`; open a round for
  its findings and the thread's verdicts; an implementation loop's plan check is round
  `p1`), the ledger, and whether it waits on the thread, the review or you. A sweep the hub
  audits (`sweep = "runs"`) lists its rules like rounds, each with what its audit found
  (`2 findings`, `no place breaks it`, `auditing`, `waiting for a slot`, `not run: …`) and
  the thread's verdict, open for the audit's findings; while they run the card reads
  `auditing 3 of 5 rules` and the loop line `sweep · auditing 2/5`. An
  implementation loop also shows its plan (revision, contract risk yes or no with the reason,
  and where `plan.md` is), its implement turn's result and gates, and what it commits.
  **Pause** or **Resume**, **Finish early** (skip to verify: end the review rounds after the
  current one and go on to the final verification) and **Stop** (after a confirmation)
  control it, as do `/loop pause|resume|skip|stop`; Finish early waits for the review
  rounds in an implementation loop, which has built nothing to verify before them, and says
  so. A stuck
  loop raises a card with **Resume** and **Stop**. A loop started from the app says what it
  runs on (`api started a review loop: low · implementer … · reviewer … (saved
  settings)`), and a screen reader hears a setup card, a stuck loop and a loop that ends
  (`api's review loop ended: clean`; `api's implementation loop ended: clean; committed
  abc1234`, `not committed: …`, or both when some repositories were committed and others
  not), in any thread. A loop that left [open risks](usage.md#the-report) says them after
  how it ended, here and in the inspector, the report dialog, the card's line and its
  notification: `clean, 1 open risk: login() accepts unknown users (auth.py:12)`.
  Once it ended, the inspector shows how, an implementation loop's commits (a short sha per
  repository), then why any other repository was not committed, and what the last commit
  check noted that is no problem (the thread wrote no `twr-commit` block, say) in quiet
  text. **Open report** reads the loop's `report.md` through the hub and shows it in a
  dialog (a sheet on a phone), with where the hub wrote it, small, and a copy button; a
  report over 256 KiB ends with the hub's marker line, and a running loop's says it is not
  written yet. A `read` device can open it. While the loop's turn is the thread's last, its
  sidebar card shows the same in a line (`IMPLEMENT LOOP
  clean · committed abc1234`, `clean · committed abc1234 · not committed: …`).
- **On a remote box.** A loop in a thread on a remote box runs as on the hub's own. Its
  setup card checks what the box has and names it (`codex isn't installed on box devbox:
  reviewing with claude-code · claude-opus-5-6 instead`), and the editor says `Runtimes as
  found on box devbox`. The box runs every runtime on its own login, so a saved reviewer
  account other than that brings the card back on the default account and says why (`box
  devbox runs codex on its own login, not account work`). When the box goes away during a
  review run, the loop line says `waiting on box devbox`, the inspector `waiting on box
  devbox` and the round `m1 waits for box devbox`, and a screen reader hears it once; the
  loop's controls still work. When the box is back the round runs again (`m1 under review
  again`) and the loop goes on, and that is said once too. While a box is away nothing
  offers to start a loop on its threads: the buttons wait and say `Box devbox is away: a
  loop can start once it is back.`
- **Settings.** **Change…** in the Loops section and `/loop settings` open the editor:
  the five presets first; the rest sits behind **Customize**, which is open when the
  settings match no preset (or there are no presets, or the hub names a problem): the implementer (the thread's own, or a runtime, model and effort), its
  workers where its runtime has subagents, the reviewer (runtime, model, and account where
  it has several), the profile, an implementation loop's plan check and commits, what a
  review loop commits, **Sweep** (the thread audits the rules, or a reviewer run per rule:
  one reviewer call per rule, the hint under it says), and **Save for** (all projects
  or this project). Only runtimes that are installed and logged in can be chosen; the
  others show why not. The reviewer's list also has the ACP presets: one that names its
  read-only mode reads `ex (acp, read-only mode)`, and one that doesn't is disabled with the
  reason ([usage.md](usage.md#acp-reviewers)); the implementer's list has none. A line
  under the reviewer's picker names every reviewer that can't be picked, with why (`Can't
  review: bare (acp preset bare names no read-only mode)`), and an ACP preset picked says
  the mode its read-only rests on and the efforts every round of the profile must use; a
  screen reader hears both with the picker. A hub that does not check its agent CLIs (`TWR_AGENT_PROBE=off`)
  can't say, so every runtime can be chosen, marked `not checked`. **Settings › Loops** shows the same editor, the projects with their
  own settings (open or remove them) and **Reset all**.

Starting, controlling, answering a setup card and saving settings need a live connection
and, on a paired device, the `operate` scope: none of them goes to the outbox. A read-only
device sees the chip, the progress and the report path, with the actions disabled.

## Tray, login and background mode

The app adds a menu bar item on macOS and a tray icon on Linux. It shows how many
items need you in every workspace of the connected hub, lists up to five of them (the
shown workspace's first, under their workspace's name when there are several) and has
quick actions for **Start Hands-Free** (it brings the window forward, opens the
conversation and starts a [hands-free conversation](voice.md) with the orchestrator), **Catch
Me Up** (it brings the window forward and shows a [briefing](voice.md#briefings) in the
orchestrator's conversation, read aloud), Launch at Login, background mode, updates and Quit.
Choosing an item shows the window, switches to its workspace and opens it in Needs you.
The Dock icon (macOS) and Unity-style launchers (Linux) show the same count as a badge.
The shown workspace's items are live; the others' are read every 15 seconds, as the
sidebar reads them, also while the window is hidden. A stopped hub is not started to ask it.
On Linux the icon needs a StatusNotifierItem host: the tray of Omarchy's bar (the Omarchy shell's on current releases, Waybar's `tray` module on older ones),
KDE Plasma, or GNOME with the AppIndicator extension. Without one, Settings says so
and background mode stays off, so the window can always be brought back.

Settings › General › Application has four switches:

- **Launch at login.** On macOS this registers a login item (macOS may ask you to
  allow it in System Settings › General › Login Items). On Linux it writes
  `~/.config/autostart/tools.twr.desktop.desktop`, which Omarchy (through uwsm),
  GNOME and KDE start at login. AppImages are started through the image itself. twr
  only removes an autostart entry that it created.
- **Show in menu bar / Show tray icon.**
- **Notify me of new requests** (on by default). A new permission or question, a confirm
  or delete card, or a loop's setup card or stuck loop, in any workspace posts a system
  notification while twr's window isn't in front: hidden in background mode, minimized, or behind another app. It names the
  thread and the workspace (`api · client-x`, *Asks for permission*) and, for the hub's
  cards, what kind of card it is (`twr · client-x`, *Asks you to confirm what the
  orchestrator proposed*, or *Asks you to confirm a deletion*), never what is asked or which
  threads a card would delete. Clicking it
  shows the window in that workspace at the request; it never answers it, and the
  request's buttons wait 600 ms after the window shows, as always. A notification goes
  away once its request is answered, anywhere, or when you bring the window to the front.
  What waits when twr starts or reconnects is not news, nor is what comes while you look
  at the window. Requests that come within a second go out together, and more than three
  as one (*4 things need you*). The system's Do Not Disturb and Focus settings apply.
  macOS asks whether twr may notify the first time it does (System Settings ›
  Notifications changes the answer later); a build macOS won't let notify, such as some
  ad hoc signed ones, shows nothing. The diagnostics log records the first notification
  posted, a system without notification support and notifications that failed. A loop that
  ends notifies once too, with how it ended (`api · client-x`, *Review loop clean after 6
  rounds*; an implementation loop adds *committed abc1234*, *not committed: …*, or both), under the
  same rules: not when it ended while you looked or before twr connected, and more than three
  at once as one (*4 loops ended*); it goes when clicked or when the window comes to the
  front. How this relates to the hub's `[notify]` command and the TUI's notifications:
  [notifications.md](notifications.md#the-desktop-app).
- **Keep running when the window is closed.** Closing the window hides it instead,
  so terminals, the hub connection and the badge stay live. A login launch then starts
  hidden on Linux. macOS 13 and later do not always tell an app it was opened at login, so
  the window may appear; close it and twr stays in the menu bar. Open twr again from the tray, the Dock or your launcher (a second launch
  shows the existing window). Quit from the tray menu, File › Quit (Ctrl-Q on Linux) or
  Cmd-Q on macOS.

## Updates

| Install | How it updates |
|---|---|
| macOS, Developer ID signed (also from Homebrew's cask) | Downloads in the background; **Restart to update**, or it installs when you quit |
| macOS, ad hoc review build | Notifies and links the new disk image (macOS only swaps in signed updates); or run `install.sh --desktop` again |
| AppImage | Downloads in the background and replaces the AppImage file |
| Debian/Ubuntu package | Notifies with the `sudo apt install ./…deb` command and a download link; or run `install.sh --desktop` again |
| Arch package | Notifies; update with `pacman -U` and the new package, or run `install.sh --desktop` again |
| AUR (`twr-desktop-bin`) | Your AUR helper updates it with the system (`yay -Syu`, Omarchy's **Update**); the app also notifies |

The app checks the latest GitHub release 45 seconds after launch and then every six
hours. Turn this off, or check by hand, in Settings › General › Updates or Help › Check for Updates.
It only reacts to a release once that release has the installers and update metadata for
this platform. Self-updating builds verify the download against the SHA-512 in the
release's `latest-*.yml`, and on macOS against the app's code signature. An AppImage also
needs the image's SHA-256 in `desktop-sha256sums.txt`, checked with its signature
(`desktop-sha256sums.txt.sig`, the release key `twr update` uses) when the download
completes and again before the image is replaced: someone who can change the release's
files but does not hold the release key cannot get an AppImage installed. A release without
that signature (one published before signing existed, or one still being attached) is never
installed automatically: the AppImage offers it as a manual download instead. The hub and its
agents keep running through an app update. Each app build keeps its engine in its own
content-addressed directory, so a running hub's executable is never replaced.

## Diagnostics

twr keeps a local log (`twr-desktop.log`, rotated at 2 MiB) in the folder shown by
**Help › Open Log Folder** and in Settings › Advanced › Diagnostics (`~/Library/Logs/twr-desktop`
on macOS; under the app's configuration folder on Linux). The log records startup, update checks, hub connection failures, renderer errors
and crashed helper processes. Chromium crash reports are kept on disk and never uploaded.
If the window's page ends unexpectedly (out of memory, a GPU failure), twr reloads it, up to
three times in five minutes, then asks whether to reload or quit. A window that stops
responding offers Wait or Reload; the question closes itself if the window recovers.
Reloading keeps the hub, its agents and open terminals.
**Settings › Advanced › Diagnostics › Copy diagnostics** (or **Help › Copy Diagnostics**) copies the
version, install kind, platform and session details, GPU status, memory use and the recent
log. Tokens, keys, URL credentials and your home folder path are removed first.

## Architecture and extension points

- `crates/twr-app`: Rust application projection and `twr-desktop-bridge` stdio companion.
  The companion uses `twr-core::Client`, peer-credential checks, protocol negotiation,
  `ClientFold` snapshots and gap-free subscriptions. Snapshot fold mismatches fall back
  to replay. Missing blobs leave a visibly incomplete, non-actionable request, rather than
  repeatedly breaking the entire stream. A mutation is retried only when the hub protocol proves it was not executed; uncertain outcomes are never blindly replayed.
  The companion reads one JSON request per stdin line with `id`, `method` and `params`.
  Optional fields go alongside them.

  | Field | Forwarding rule |
  |---|---|
  | `once: true` | Use at most one hub connection for the call, even if the hub proves it never executed the request. Once writing starts, a connection-level refusal preserves the hub's error. A lost reply leaves execution uncertain. |
  | `hub: "<session>"` | Send only on a connection whose `hello` reported this `hub_session`. Use the session from the `connection` or `state` line the request acts on. A changed or missing session returns `not sent: hub changed (…)` before writing. |
  | `deadline_ms: N` | Make one delivery attempt within a positive integer number of milliseconds, capped at 600,000. The deadline starts at receipt and includes connection setup and reply hydration. On expiry the bridge releases the call slot and discards the connection. The error is `not sent: deadline exceeded` before writing or `delivery unknown: deadline exceeded` once writing starts. |

  A forwarded-call error starts with `not sent: ` when no request bytes were accepted.
  This includes a full call pool (`not sent: too many pending operations`) and duplicate
  pending IDs (`not sent: a request with this ID is still pending`). Request-level hub
  errors retain `rpc_error`. Bridge-local methods use their usual error text. Older
  companions ignore `once` and `hub`. The bridge clears its idle RPC pool when the control
  connection comes up or is lost, and discards connections whose reply hydration failed.

  `desktop.cancel` takes the forwarded call's ID in `params.id`. It returns
  `{"cancelled":true}` for a pending call whose write has yet to start, and the original call
  returns `not sent: request cancelled`. An unknown, finished or already written call
  returns `{"cancelled":false}`. The bridge checks cancellation before each write, after
  acquiring the connection and verifying the hub session.

  `desktop.subscribe {thread, since?, subscription}` streams one visible transcript.
  Its `{"ok":true,"head":N}` reply gives the hub head at subscription time, when supported.
  Events after `since` through `head` are replayed, followed by live events. Each event
  line has `type: "thread"`, `thread`, `subscription` and `event`. The last line for the
  subscription has `ended: "replaced"` when a later-arriving subscription takes over, or
  `ended: "error"` and `error` on failure. Failure also emits `transcript-error` for older
  clients. Replacement can arrive before the ack. If it names the client's current
  subscription, the client subscribes again.

  Control streams use a monotonically increasing `generation`, starting at 1. A
  `connection` line with `connected: true` opens a generation. Its first `state` line is
  the snapshot, followed by updates until the `connected: false` line. A disconnect
  reports the last connected generation (0 before any connection) and `error`. Connected
  and state lines carry `hub` when the hub reports a session. Clients waiting for a
  snapshot match the generation of the last `connected: true` line. Older companions
  omit `generation`.
- `twr-core::slash`, `routine`, `card_order`, `config_edit`, `blob::hydrate_item` and `paths::project_param`:
  behavior shared by TUI and graphical clients. Rendering is separate from reducers.
- `clients/desktop`: window lifecycle, isolated and validated IPC, terminal processes,
  login environment, packaging and the companion transport. The renderer has no Node API.
  Only the main frame can use the preload API; model Markdown has no raw HTML or remote images.
- `clients/shared`: React components, typed action catalog and presentation of normalized
  events. It does not decide permissions or maintain a second thread-state reducer.

The bundled executables are copied to a content-addressed private engine directory before
starting a hub. A hub therefore keeps a stable executable path after an AppImage mount or
macOS translocated app disappears. Linux packages ship the engines' SHA-256 digests in
`resources/bin/digests.json` (written by `npm run build:rust`), so a launch does not hash
the engines again, even from an AppImage's new mount path; each copy is verified against
those digests, and a manifest that does not match its engines is ignored. The Mac app
leaves the manifest out, because signing the app changes its engines after the digests
were taken: it hashes its engines once and keeps their digests, keyed by the bundle's paths. Existing engine versions are retained while hubs may
still use them. Restarting or updating the desktop never silently stops an existing hub.

Packaged builds strip `--remote-debugging-port`, `--remote-debugging-pipe` and Chromium's
fake-media switches, and their Electron fuses refuse `--inspect`, `NODE_OPTIONS` and
`ELECTRON_RUN_AS_NODE`, so another process running as you cannot drive the window, which can
answer requests and open terminals. The test suites need those switches:
`TWR_DESKTOP_TEST_AUTOMATION=1` keeps them, but a packaged build honours it only when its own
resources folder holds the QA marker `twr-qa-automation` (`desktop/automation.ts`); otherwise
it logs that it ignored the variable and removes it. Release packaging never writes the marker
and the release jobs fail if an installer carries it. `npm run test:qa:mac` adds it to a copy
of the app; Linux CI adds it, as root, to its test installs. The marker is only as protected
as the app's files:

- Debian and Arch packages install root-owned files: only root can add it there.
- On macOS, the marker inside the bundle is covered by its code signature. An app in
  `/Applications` is also protected by macOS's App Management privacy setting (macOS 13 and
  later), which stops a process without that permission (or Full Disk Access) from changing it,
  even when the user owns the files. A copy elsewhere with the marker added has a broken
  signature, which should make macOS ask before it reads the app's keychain items (saved remote
  hubs and offline history); this was not tested.
- An AppImage, or a portable archive in your home folder, is yours to rewrite, and on Linux any
  process running as you can already read the secret service and the hub socket: there the
  marker keeps a stray environment variable from opening remote debugging, not a determined
  process running as you.

The iOS and Android clients share this React UI and Rust projection through an
authenticated gateway. Native vaults keep device credentials out of the web renderer.
See [mobile development, trust model and verification limits](mobile.md).

## Verification

```sh
cargo test --locked -p twr-app -p twr-core -p twr-tui
cargo clippy --workspace --all-targets --locked -- -D warnings
cd clients
npm test
npm run build
npm run test:integration
npm audit
```

Integration launches **real Electron and a real temporary hub**, with twr's deterministic
fake adapter and a disposable login executable. It covers request revisions, streaming,
first-turn streaming, small-model disclosure and suggestion acceptance,
terminal input and attach, terminal keys/reload, interactive account login, config conflicts,
memory, renderer boundaries, narrow navigation, and the independent hub lifetime. Its second
script, `scripts/loops-integration.mjs`, drives a review loop through the app with a fake
reviewer: the Review loop offer and `[loops] offer_review`, the setup card and its 600 ms
rule, the editor, the chip, the inspector's progress and controls, the loop's end, a second
run from `/review`, `/loop`, a stuck loop, the notifications, Settings › Loops, and the
keyboard and screen-reader text of each. Then an implementation loop: Send as
implementation loop with no saved settings raises the card holding the task, **Run without
a loop** sends it as a message, **Start and save** runs the plan, the implement turn, the
review rounds, the report and the commit (the script commits for the fake thread), its end
notifies, and the New thread form's switch starts one that ends `not committed`. Then loops
on a remote box: a dial-in `twr runner` of box `lab` on the same machine, with its own fake
Codex and Claude Code, which its agent probe finds. The setup card names the box when its
reviewer is not installed there, and comes back on the default account for a saved reviewer
account; the runner stopped during a review run makes the loop wait on its box, said once,
with its controls working and its wait shown again after a reload and a reconnect; started
again, the loop goes on from the same round and ends; an implementation loop on the box
commits; with the box away no start is offered. Then an ACP preset as the reviewer (the
hub tests' scripted ACP agent, beside a preset with no review mode and one whose mode is
`default`): the pickers of the setup card, Settings › Loops and a project's editor, the
card's warning, a loop on it to its end, and the preset removed from the config. With `TWR_LOOPS_SHOTS=<dir>` it also saves each
step in both themes, at the default size and the minimum width, with its accessibility tree.
`TWR_LOOPS_WINDOW=<width>x<height>` (`TWR_LAND_WINDOW` for the landing suite) runs it in a window of that size, such as a CI runner's
`1024x674`, where the requests in the conversation scroll in their own area and the script
scrolls to their buttons as a person would. It runs against the debug build only. Debug
fixtures use the existing debug-only user token inside their own private `TWR_HOME`; release
builds ignore that token. No real account or existing workspace is used.

The third script, `scripts/land-integration.mjs`, lands a fake thread's commits in a throwaway
repository: the land card's counts and commits, Cancel and Land, `main` and its checkout after
each, and a conflict that came up while the card was open, refused and put into the thread's
message box. `TWR_LAND_SHOTS=<dir>` saves each step. It runs against the debug build only.

The hub the app starts for the main suite's second workspace (`side`) doesn't take that
token: like a real hub, it tells the app from an agent by its processes
([security-model.md](security-model.md#agents)). So the suite first asks its own hub,
without the token, whether it counts the suite's processes as yours, and stops with the hub's
reason when it doesn't. On macOS 27 that happens when the suite runs as a background job of
a shell that has already exited (`( npm run test:integration ) &`). Run it from a shell that
stays open until it ends.

`npm run test:qa:mac` exercises the packaged app through LaunchServices. It adds manager
navigation, slash-command target/flag checks, queue take-back, jobs and cancellation, memory
and context editing, park/resume, workspace switching, deletion/restoration, orchestrator
routing, and single-message read-aloud through a silent command engine. See
[the QA and parity record](desktop-qa.md) for the tested scope and limits.

`desktop.yml` builds Apple Silicon packages and produces portable Linux bundles on
Ubuntu 22.04. The Arch job consumes that same bundle, exercises it on a headless
native Wayland compositor and builds the PKGBUILD. A headless compositor
cannot certify every GPU, fractional-scaling or Omarchy configuration: run the app on an actual
Omarchy desktop with your normal input method and monitor scale before publishing a release.

## Packages

The macOS app requires Apple Silicon and macOS 13 or later. Linux bundles target
x86_64 with glibc 2.35 or later (Ubuntu 22.04 and current Arch/Omarchy). Release
packaging rejects ELF dependencies above GLIBC 2.35, GLIBCXX 3.4.30 or CXXABI 1.3.13.

Build macOS packages on an Apple Silicon Mac. Build portable Linux packages on
Ubuntu 22.04, including the native terminal module; building it on a newer Arch
system can introduce newer glibc requirements. The CI producer/consumer jobs show
the complete cross-distribution flow:

```sh
cd clients
npm run package:mac        # release/*.dmg (+ *-mac.zip and latest-mac.yml for updates)
npm run package:linux      # on Ubuntu 22.04: release/*.AppImage, *.deb, linux-unpacked/
node scripts/arch.mjs       # same portable linux-unpacked/ → checksummed Arch source
# Transfer release/arch to an Arch machine, then:
cd release/arch
makepkg                   # twr-desktop-*.pkg.tar.zst
```

Every package carries twr's `LICENSE` and `NOTICE` and `THIRD-PARTY-LICENSES.html` in its
resources folder (and, for Arch, in `/usr/share/licenses/`); **Help › Third-Party Licences**
opens the last in your browser. `npm run package` writes it with `node scripts/notices.mjs`:
the Rust crates in the bundled engines, from cargo-about with the CLI release's settings
(`about.toml`, `about.hbs`), then every npm package bundled into the app or copied into it.
Packaging fails without cargo-about (`cargo install --locked cargo-about --version 0.9.2 --features cli`; the binary needs the `cli` feature).
For a local review build, `TWR_NOTICES_WITHOUT_RUST=1` packages notices without the Rust
crates, marked incomplete at the top of the file; never distribute such a build.

The Arch package includes its own matching Electron runtime and native terminal module,
so a system Electron upgrade cannot change the app's ABI. The Arch package reuses
the portable producer's native terminal module without recompiling it. Its launcher uses the stable
`tools.twr.desktop` class for Hyprland rules. Chromium's sandbox stays enabled.

The AUR package `twr-desktop-bin` installs the same files from the release's
`twr-desktop-<version>-linux-x64.tar.gz`. `node scripts/aur.mjs <archive>` writes its
`PKGBUILD` and `.SRCINFO`. CI builds that package from the identical archive, checks
`.SRCINFO` against `makepkg --printsrcinfo`, and installs it over the release package; each
release pushes it to the AUR when the release environment has the AUR key
(`AUR_SSH_PRIVATE_KEY`, below). It is not on the AUR yet. Its dependencies are what namcap
finds the bundle's ELF files link (with `libgcc` and `libstdc++`, not the `gcc-libs` group),
plus `git`, which twr runs, `libsecret`, which Chromium loads for the keyring, and
`hicolor-icon-theme`, whose folder holds the icon. namcap's remaining reports are expected:
ELF files under `/opt` (the self-contained bundle), the setuid `chrome-sandbox`, and `git`
and `libsecret` as possibly unneeded. The packaged app leaves out node-pty's Windows-only
sources (`deps/`, `src/` and the `win32` prebuilds), which namcap would otherwise read as a
dependency on Python.

`release/omarchy-pkgs/` holds a recipe for the same archive in Omarchy's own package
repository (omacom/omarchy-pkgs), with the steps to submit it; it has not been submitted.

`install.sh --desktop` installs the release's Arch package, `.deb`, AppImage or Mac app, checked
against the signed `desktop-sha256sums.txt` ([install.md](install.md#desktop-app)). The Homebrew
tap `ignaval/homebrew-twr` has a formula for the CLI (`twr`, the release archives) and a cask for
the app (`twr`, the disk image), written for each release by `release/homebrew/render.py` from
the release's checksums; the cask needs a Developer ID signed, notarized app, because Homebrew
quarantines what a cask installs.

### Releases

Pushing a stable `v<version>` tag runs `release.yml`. That publishes the CLI release,
calls `desktop.yml` for the same commit (with all of its QA), then attaches the installers,
update metadata and `desktop-sha256sums.txt` to the release. Prerelease tags skip the
desktop. Keep the following secrets in the protected `release` environment (never repository-wide
secrets, which pull-request runs can read):

- `CSC_LINK`, `CSC_KEY_PASSWORD`, `APPLE_ID`, `APPLE_APP_SPECIFIC_PASSWORD`,
  `APPLE_TEAM_ID`: a Developer ID certificate (base64 `.p12`) and notarization
  credentials, required for a desktop release. The Mac app is signed, notarized and stapled,
  and `latest-mac.yml` is published so Macs update themselves. The caller explicitly passes
  these five secrets to `desktop.yml`; its Mac job reads their values from the protected
  environment after approval. Missing values fail before the build instead of producing
  an ad hoc release. Notarization usually takes minutes, but a
  new team's first submissions can wait hours at Apple, so the release's Mac job allows
  five.
- `AUR_SSH_PRIVATE_KEY` (optional): the key registered on the
  `twr-desktop-bin` AUR account. With it, the release pushes the new PKGBUILD to the AUR.
  Otherwise, push the `twr-desktop-aur` workflow artifact by hand.
- `HOMEBREW_TAP_DEPLOY_KEY` (optional): a deploy key with write access to `ignaval/homebrew-twr`. With
  it, the release pushes `Formula/twr.rb` and, when the Mac app is Developer ID signed (the
  release has `latest-mac.yml`), `Casks/twr.rb`, after checking the signatures of the
  checksums they come from. Otherwise they are in the `twr-homebrew` workflow artifact.

`TWR_RELEASE_SIGNING_KEY_P256`, which signs `sha256sums.txt.p256.sig`
([development.md](development.md)), also signs `desktop-sha256sums.txt.p256.sig`, the signature
`install.sh --desktop` checks on a Mac.

macOS packaging supports normal electron-builder signing/notarization credentials when
provided by the release environment. After packaging on macOS, `npm run test:packaged:mac` launches the actual app through
LaunchServices in a temporary installation to check production user authentication, the
bundled engine and native terminal. `package:mac` produces an ad hoc signed local review
installer. For Developer ID signing and notarization, use `npm run package -- --mac --arm64`
with the release environment’s signing credentials; that path retains hardened runtime. The CI workflow uploads review
artifacts and does not publish or install them automatically.
Review builds select the ad hoc identity in pull-request CI. Before uploading the
installer, CI verifies the complete app signature and checks that it is ad hoc,
with no signing team. These signatures require no Apple account; Developer ID
signing and notarization remain the distribution path for public releases.

With the hardened runtime, electron-builder signs every Mach-O file in the bundle: the app with
`packaging/entitlements.mac.plist` (JIT and the microphone), and the Electron helpers, the
three engines in `Resources/bin` (`twr`, `twr-desktop-bridge`, `twr-mobile-gateway`) and
node-pty's `pty.node` and `spawn-helper` with electron-builder's inherited entitlements (JIT,
unsigned executable memory, no library validation), each with a secure timestamp. electron-builder
notarizes and staples the app before it makes the disk image and the update zip, so both hold
the stapled app. The packaged QA drives a copy of the app with the QA marker added: for a
Developer ID build that copy is signed again ad hoc, without the hardened runtime, because
macOS checks a notarized app's seal on its first launch even when it isn't quarantined. The
copy's update policy is therefore the ad hoc one; the release app's own signature is checked
by `codesign`, `spctl` and `stapler` in `desktop.yml`.


### Needs you across workspaces

Needs you is the [attention dock](#threads-and-attention-dock) expanded (its expand button, the
palette's **Needs you**, a phone's Needs you badge, the tray and notifications). It groups
requests by hub and workspace. Filter it to permissions,
questions, completed work that needs review, or other issues. J/K and the up/down arrow
keys move between current requests outside text fields and dialogs; Previous and Next provide
the same controls on touch screens. Number keys answer only the focused request's
current revision, once it has been on screen for 600 ms. Inputs keep their normal typing behavior.

Other workspaces show a summary with an Open action. Open the workspace before
answering so the full live request and its current revision can be reviewed. Saved
summaries for disconnected hubs are labeled; they cannot authorize a response.
Refresh reads each running workspace without moving your active conversation.
Only one refresh runs at a time. It lists the workspaces with `twr ws list --json --detail`,
which asks every hub at once for its threads and requests and waits up to 3 seconds for
each, so the refresh opens no connection of its own. If the listing takes longer than 5
seconds or fails, the refresh uses the last list that worked and reads each running
workspace over a short-lived read-only connection, as it does with a CLI too old for
`--detail`.

### Search saved conversations

Use **Search conversations** in the header's **⋯** menu or Cmd/Ctrl-F. Search matches saved messages,
tool input and output summaries, reports, and recorded decisions in the active
workspace, including archived agent output and text moved to the blob store. Filter
by conversation to narrow the results. Search older events continues through older
pages, including pages without matches. The first archive read after an upgrade may take
longer while an existing archive receives its search index.

Each result names its conversation, who it came from (You, Agent, Tool, Reasoning,
Orchestrator, Decision or Update) and when. Selecting a result opens its exact event and
surrounding history, labeled the same way with the hub and workspace. It keeps your current
message destination and draft. Large context fields carry a display-truncated marker. The bounded view
retains the event id and sequence and omits runtime extras and blob references.
Use `twr events THREAD --hydrate` to read the full recorded data. Search runs on
the hub, so it requires a connection to that workspace.

## Layout and offline recovery

The window reopens with the size, position and maximized or full-screen state it had when
it was last moved, resized or closed (saved in the app's `desktop.json`). It is moved and
shrunk to fit the display that shows most of it; if that display is gone, it keeps its size
and opens in the default place.

Settings › General › Layout & text has a **Compact layout** switch, **[Thread strip](#threads-and-attention-dock)**, **While you were away** and the interface and code text sizes (Small, Default, Large, Extra large; a size an earlier version saved shows as Custom). Drag the sidebar's right edge or the inspector's header edge, or focus the separator and use Left/Right, Home or End. Widths are constrained to fit a tiled window and saved on this device. Ctrl/⌘ with + or = makes both text sizes a pixel larger, Ctrl/⌘ with - a pixel smaller and Ctrl/⌘+0 resets them (also the View menu's **Larger Text**, **Smaller Text** and **Actual Text Size**, which replace page zoom), within the same bounds and saved the same way. Mobile conversation text follows the system text-size setting; chrome and terminal sizes use a bounded scale so their controls remain usable.

Recent conversations and message drafts are encrypted locally using the macOS keychain, a Linux secret service, iOS Keychain or Android Keystore. Linux sessions without an unlocked keyring keep live operation available and report that encrypted persistence is unavailable; no plaintext fallback is used. History is bounded, retained for up to seven days and can be cleared in Settings › Advanced. Configuration/editor drafts stay in memory because they may contain credentials.

When a saved hub is offline, the app shows dated cached history with request buttons disabled. Plain messages can be saved in the outbox for their original workspace and destination, their attached files with them; a message escaped with `//` or `\!` (as Take back puts one back) is a plain message. Reopening the app preserves the original request ID; reconnecting retries that ID within 23 hours. An expired receipt or an unknown delivery outcome requires review in the conversation before a new message is sent. Removing an outbox entry never recalls a message already delivered to the hub. Shell commands, slash commands and permission answers require a live connection. Forgetting a hub removes its local encrypted history, drafts, outbox and bootstrap metadata.

See [remote setup and QR pairing](remote-clients.md) and [thread attachments](attachments.md) for the shared desktop/mobile flows.
