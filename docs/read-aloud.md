# Reading aloud

twr can read the orchestrator's messages aloud (and, in the desktop and mobile apps, listen to
what you say back: [voice.md](voice.md)):

- **as they come**, with `/read on` (live mode);
- **on demand**, with `/read N` for the last N messages.

The voice is the one of the machine you listen on: macOS's own voices (its Premium and
Enhanced ones too), twr's own [local neural voices](#twrs-own-voices) (Kokoro, Supertonic,
Piper, on macOS and Linux), speech-dispatcher on Linux, or a program of your own; one per
language if you like ([below](#a-voice-per-language)). When the TUI runs on a server over SSH or mosh, your laptop
does the speaking: the text reaches it over an SSH connection of its own, and nothing plays on
the server.

## What is read

A message is one finished text of the current orchestrator: a reply, or a text it wrote before
a tool call ("Let me check the api thread"). Each one is read when it is complete, not while it
streams; only a program that asks to follow a turn hears its answer as it is written
([below](#as-it-is-written)).

Never read:

- thinking;
- tool calls and results;
- your own prompts;
- worker threads' texts (except with `/read N` in a dive);
- the hub's updates and cards (with `"attention"` in `[speech] read`, a short sentence says
  that a card needs you: [below](#hearing-when-something-needs-you));
- [summaries](tui.md#routine-updates-and-summaries);
- the turns twr runs for itself: the handoff to a new orchestrator and the old one's summary
  before it, a context compaction (yours, one you accepted from an offer, or the hub's idle
  one).

A thread moved to another runtime or account gets a handoff in front of the next message it
runs; that message's reply is read like any other.

In live mode, `[speech] read = ["replies"]` leaves the commentary out, and `turn_from =
"mine"` reads only the turns you started. `/read N` reads any of the conversation's messages:
you asked for them.

### Hearing when something needs you

For a hands-free session, add `"attention"` to `[speech] read`:

```toml
[speech]
read = ["replies", "commentary", "attention"]
```

The speaker then also says, in live mode, when an attention item is raised in the workspace:

| Item | Said |
|---|---|
| a permission | `api needs your permission` |
| a question | `docs has a question` |
| a failure | `api failed` |
| a review | `api needs your review` |
| a hung turn | `api seems hung` |
| a stall | `api is stalled` |
| the hub's own ("which thread did you mean?", the orchestrator's proposals) | `twr has a question for you` |

Each is a fixed sentence and the thread's name, nothing more: never what the card says, the
command or anything an agent wrote. Answer on screen, or by voice.

- **New items only.** A permission sent again with new input while it is open is not said
  again. One answered within two seconds (five for a failure, which twr may retry by itself)
  is never said.
- **One per thread.** Items of a thread raised close together are said once, as the most
  urgent of them. One still waiting on the speaker is replaced by the thread's next.
- **Never stale.** Once every item an announcement was about is answered or withdrawn (or its
  thread stopped), it is dropped if it still waits behind a message. One being said ends.
- **Live only.** An item raised while the speaker was away (or with live mode off) is never
  said later, nor counted with the missed messages; it is on screen. Stop, pause and skip act
  on announcements as on messages.

A hub older than announcements refuses `"attention"`: the speaker says so once and reads
without them until twr is updated there.

The words are read as written. Only markup changes:

- emphasis, heading marks and quotes go;
- a link reads as its text, and a bare URL as "link to github.com";
- inline code reads as itself when it is short, else as "code";
- a code block is announced ("code block, 12 lines, rust");
- a table is read row by row;
- a path of three parts or more reads as its last two and its line: "src/app.rs, line 120";
- control characters, invisible characters, emoji and box drawing are dropped.

No model rewrites anything.

A voice says a message in chunks of up to 300 characters, whole sentences while they fit. When
a message's first sentence is longer than 80 characters, its first chunk ends at a clause
instead (after a comma, a semicolon or a colon, or before a Spanish `¿` or `¡`, leaving at
least 12 characters on each side): twr's own voices make a sentence before they play it, and
a shorter first one is heard sooner (Kokoro: about half the wait for a 100-character sentence).
The cut is never between two numbers (`1, 2`), inside brackets or quotes, or after something
read as code, a URL or a path. Every word stays, in order; only the first chunk is cut so.

### As it is written

A program that drives a speaker (the desktop app's voice mode) can ask the hub to read a
turn's answer while the orchestrator is still writing it: `speech.request` with `follow`. The
speaker starts on the answer's first complete sentence and goes on as more comes; once the
answer is stored, it says only what it had not said yet. What is read is the answer only, cut
where it reads by itself:

- whole blocks (a paragraph, a heading, a list item, a closed code block, a table at its end),
  or whole sentences of a paragraph where no emphasis, inline code or link is still open; never
  inside a code block whose closing fence has not come (it is announced once it closes), and
  never after an abbreviation, an initial or a number;
- each piece is read the same way a finished message is (links, paths, code blocks).

If the stored answer does not go on from what was read (the runtime rewrote it), nothing more
of it is read and the speaker says "message cut short; the rest is on screen". Nothing is read
twice.

How early depends on the runtime:

| Runtime | Followed |
|---|---|
| Codex | Codex says when it starts a text whether it is commentary or the final answer (`phase`), and twr carries that onto each streamed piece: the final answer is read from its first sentence on; commentary never. A final answer whose pieces carry no phase (an older twr adapter on a runner) is read whole once stored |
| Claude Code, ACP agents, Grok Build, others | which text is the reply is known only at the turn's end (the last one; the ones before are commentary): it is read whole then, as before, and only when the turn completed and no tool came after it. A turn interrupted, failed or cut off (its thread stopped) may have stopped at a text written before a tool, which is no answer, as is a text a tool call or result came after ("I'll run the tests", the tool, nothing after): nothing of it is read, as followed or asked for once it ended |

A running follow ends when the turn ends. A follow requested after completion can also read
finals stored after the turn ended, provided they are tagged with that turn and qualify as
its answer.

Everything else stays as it is: stop, pause, skip and live mode act on a followed answer as on
any message (stopped, nothing more of that turn is read, also stopped on the speaker itself:
`s`, or `stop` on its control input, and its hub sends nothing more of it; skipped, the rest of
that message is dropped); handoffs, compactions and turns taken back are never read (taken back
while it is read, what was not said yet is dropped); a request with `speaker` reads on that
speaker only. A later request, or `/read stop`, ends the follow on the speakers it reaches,
in the order the hub took them: one taken earlier that reaches a speaker after a later one
(it waited on another speaker) is not sent to it and ends nothing there. With live mode
on, the turn's reply is read once: the speaker learns of the follow as the hub takes the
request, and the live copy of the turn that comes after is the follow's to read (one already
being read when the follow came is stopped there, and the follow reads it).

## Live mode and on-demand reading

| Command | Does |
|---|---|
| `/read on`, `/read off` | read every new message of this workspace's orchestrator, on every speaker connected to its hub; or stop doing so. Nothing said before `/read on` is read |
| `/read`, `/read N` | read the last message, or the last N (up to 50), oldest first. It stops what was being read and empties the queue |
| `/read N --orch` | in a dive, the orchestrator's messages rather than the thread's |
| `/read N --on <speaker>` | only on that speaker (its name or device) |
| `/read this` | the long message selected in the conversation (`Shift-←`, then `Shift-↑`/`Shift-↓`; a short one is never selected: use `/read N`) |
| `/read stop` | stop now and empty the queue; live mode stays as it is |
| `/read pause`, `/read resume` | pause; resume. `say`, `spd` and command engines restart the sentence they were in |
| `/read skip` | end the message being read; go to the next |
| `/read status` | the speakers connected, live mode on each, what is read |
| `/read voice <name>`, `/read rate <wpm>` | set the speakers' voice or speed (80 to 500 words per minute), kept on each speaker's machine |
| `Ctrl-R` | stop, while something is read |

While a speaker reads, the status bar says `🔊 reading 2/5 · Ctrl-R stop` (`[read]` with
`[tui] colors = "none"`), and the message being read has `▶` in front of it.

Live mode belongs to each speaker and each workspace. It is kept on the speaker's machine, so
a laptop can read aloud while a phone doesn't, and it stays on across restarts. When several
workspaces read aloud on one speaker, each message starts with its workspace's name.

In the **local desktop app**, the speaker button in the conversation's top bar toggles
automatic reading for this computer and workspace. Its highlighted speaker means on; the
crossed-out speaker means off. The tooltip names the state and scope. It follows the saved
live setting and changes made through `/read` or voice mode, including when the local TUI's
speaker is doing the speaking. Opening a local desktop conversation attaches the speaker
with its saved live setting. Turning it off stops the current automatic reply and drops
queued automatic replies for this workspace; explicit `/read` requests and other workspaces
keep their existing behavior. Turning it on reads new replies under the usual speech rules.

The button is also available in deep dives: it still controls the **orchestrator's** replies,
not automatic reading of worker messages. Use `/read N` to hear a worker on demand. Playback
pause remains independent of the live setting. A disconnected or unavailable speaker shows
an unknown state instead of claiming live mode is off; reconnecting reads the actual setting.
The button needs no microphone or speech recognition model. It is not offered for remote hub
views or phones, whose speaker bridge does not expose the same local device controls.

A speaker that was away (the laptop slept, the connection dropped, the hub restarted) reads
what was said meanwhile, if it was said in the last two minutes (`[speech] catchup_secs`).
Older messages are counted: "4 earlier messages came while I was disconnected; they're on
screen". No message is read twice by live mode, whatever reconnects. A message whose reading had
started is not read again.

## Speakers

A speaker is what speaks. There are three kinds:

- **The TUI itself.** When the TUI runs on the machine you listen on (not under SSH or mosh),
  it speaks by itself. Nothing else is needed. `[speech] local = "off"` turns that off, and
  `"on"` makes even a remote TUI speak (out of the remote machine's speakers). It is the
  speaker of every workspace, not only the one the TUI shows. A TUI opened with `--socket`, or
  a thread's agent's TUI, never speaks by itself.
- **`twr speak`** on your laptop, for a TUI on another machine:

  ```
  twr speak --ssh myserver
  ```

  It connects to `myserver` with your ssh config and keys, as `ssh myserver twr speech feed`
  does, and reads aloud what that machine's hubs send: every workspace there where live
  reading is on, or only `-w`'s (`twr -w work speak --ssh myserver`). Without `--ssh`, this
  machine's own hubs, the same way. Keys in its terminal: `s` stop, `p`
  pause or resume, `n` skip, `q` quit. It needs twr installed on both machines.
- **`twr remote`**, which does both in one command:

  ```
  twr remote myserver          # mosh myserver -- twr, with twr speak --ssh myserver beside it
  twr remote myserver --ssh    # ssh -t myserver twr instead of mosh
  twr remote myserver -- -w work   # the remote twr opens workspace work
  ```

  Arguments after `--` go to the remote `twr`. The speaker reads aloud every workspace of the
  server where live mode is on (`twr -w work remote myserver`: that one only).

  The speaker runs in the background while the session lasts, logging to `speak.log` in twr's
  data directory, and stops when you quit the session. It has no terminal, so its ssh can't ask
  you anything: it needs your key in an ssh agent (or a ControlMaster connection) and a host
  already in `known_hosts`. Without them, `speak.log` says why.

Only one speaker of a machine speaks for the same hubs. If the TUI's own speaker and a `twr
speak` run on one machine for its own hubs (or two `twr speak --ssh` for one server), the
second one waits and takes over if the first one goes. A speaker for another machine's hubs is
not held up: the TUI's own speaker on your laptop and `twr speak --ssh myserver` both run.

`twr speak --control stdio` is for a program that drives a speaker: controls on stdin and
what it plays on stdout, one line each. The desktop app's voice mode runs one
([voice.md](voice.md#where-it-plays)). Its stdout lines:

- `{"type":"speaker","device":"…","name":"…","engine":"…","instance":"…","features":["detached"]}` first,
  as it starts. `engine` is the engine it actually plays with: `say`, `avspeech`, `spd`,
  `command` or `neural` (`auto` is the system's engine it found, `neural` without one); a
  driver passes it to [`twr speech silence --engine`](#silence) once the speaker is gone,
  with `instance` (this speaker process's id, 32 lowercase hex digits) as `--speaker`.
  For `auto` that covers every engine that may still speak: twr's voices play inside the
  speaker and end with it, so only the system's engine can outlive it. `features`: what it says beyond these lines; `detached`, the line below. An older `twr`
  has neither;
- `{"type":"attached","device":"<device id>","workspace":"<workspace id>","attachment":"<attachment id>"}`
  (keys in this order) once a workspace's hub has registered the speaker, once per
  workspace, and again after each reconnect: from then on a request through that hub may
  name it. The workspace id is the one that hub's `speech.status` gives as `workspace`
  (`default` for the root's), so a program speaking through one hub waits for the line
  naming its workspace; the `detached` line says when that workspace is gone. The attachment id is that hub's id of this registration, new each time (random,
  never another speaker's): a request or control naming it (`attachment`, below) reaches
  this speaker and no other. Aim at it rather than at the device id (`speaker`), which every
  speaker of the machine shares: a request that is held up while this speaker quits and the
  TUI's own takes over the device would otherwise play on that one. An older hub gives none
  (the line has no `attachment`), and an older `twr` no line with it;
- `{"type":"detached","workspace":"<workspace id>"}` once that workspace's connection ended:
  its registration and its attachment id are gone (a request naming it fails). What the
  speaker still says of that workspace (a request under way) keeps its `state` lines, only its
  own message counting as `playing`, until it is over: the last one is idle, and none follows
  until it attaches again. An older `twr` has no such line, only its `: disconnected (…)` note
  on stderr, and says nothing more of that workspace;
- `{"type":"state","workspace":…,"playing":…,"paused":…,"queued":…,"live":…,"following":…,"error":…}`
  when what it plays changes. A followed answer stays `playing` while the speaker waits for
  its next sentence. `following` is true while a follow of that workspace's hub is under way:
  from the speaker getting it until the hub says it is over (its `follow_end`, or a stop,
  another request, the hub gone) and what came of it was said, also before its first words and
  between two of its messages (a Codex answer written in several, a tool call between them),
  when `playing` is false. A program waits for `following` to go false, not `playing`, to know
  the answer was read. An older `twr` has no `following`. Two keys follow when they apply:
  `"reading":{"thread":"<thread id>","seq":<n>}`, the message of that workspace being said
  (or paused in; a followed answer's message by the seq its latest piece came with), absent
  when none is (idle, between two messages, an announcement being said), ids only; and
  `"request_only":true` with `--request-only` (below). An older `twr` has neither;
- `{"type":"stopped","silenced":true}` last, as it quits (`quit`, the end of its input,
  SIGTERM, SIGINT, SIGHUP; also while it stands by), once it ran its engine's stop for what
  it may still play (`spd-say -C` for `spd`, also after an earlier stop or a sentence that
  failed). With `auto`, each engine it played with counts on its own: an `spd` stop that
  failed is tried again at the quit even when twr's voices said the sentences since (one of
  theirs said to its end, or stopped, says nothing of speech-dispatcher), and `true` needs
  every engine that may still speak confirmed, and every sentence it stopped or saw end
  confirmed gone by its guard (its process group empty), whatever the engine
  ([below](#engines-and-settings)). `"silenced":false` when that stop failed, its program was
  missing, a sentence's guard did not confirm its group empty in time (or ever said it could
  not), or it did not finish within 3 seconds: the voice may still be speaking,
  though the speaker exits 0. A program that listens next waits for `true` (or runs
  `twr speech silence`). An older `twr` has no such line.

#### Request-only

`twr speak --request-only` (with `--control stdio` or without) is a speaker for a program
that asks for every reply itself (a voice app that listens between replies): it says only
what a request or follow naming it sends, by its `attachment`, device or name. From the
start, and again at every attach and reconnect, live reading is off for every workspace,
whatever this machine saved (`/read on`, another speaker's switch): nothing of the live feed,
no catch-up after a reconnect, no "messages came while I was disconnected", and no
announcements (`--announce` is refused with it, and `"attention"` in `[speech] read` is not
asked for). Its hub sends it no feed at all (its attach's ack names no orchestrator), and it
neither sends, starts nor moves the machine's watermarks: they are the other speakers', so a
regular speaker of the machine that comes back after it is caught up on every reply it has
not heard. A `live` control is ignored, and not saved: the machine's switch stays the other
speakers'. Its hub sends it no request or follow that names no speaker (`/read 3` in the
TUI reads on the other speakers only). Its `attached` line ends with `"request_only":true`
(`{"type":"attached","device":…,"workspace":…,"attachment":…,"request_only":true}`), and so
does each `state` line. A hub older than request-only speakers refuses its attach (`unknown
field`), and it stays unattached there (its note says why) rather than be sent what is meant
for every speaker: update twr there and restart the hub.

To keep a speaker running whenever you're logged in, `twr speak --ssh myserver --print-service`
prints a LaunchAgent (macOS) or a systemd user unit (Linux) to install yourself. twr installs
none. A service has no terminal either, and may not see your login's ssh agent
(`SSH_AUTH_SOCK`): give its ssh a key it can use without asking, in your ssh config.

### Over SSH and mosh

The text goes from the server to your laptop over an SSH command of its own, never through
your terminal session:

- **No forwarding.** It uses no port forwarding, no socket forwarding and no new listener. It
  works when the server's sshd disables forwarding, and it adds `ForwardAgent=no`,
  `ForwardX11=no` and `ClearAllForwardings=yes`.
- **mosh plays no part.** mosh carries only screen state, has no port forwarding, and drops
  every escape sequence but a few. So the speaker's SSH connection is separate from your mosh
  session.
- **Terminals can't carry speech.** A terminal plays a bell or a tone at most, so text in the
  session could never be heard on your laptop.

What it needs:

- **ssh that doesn't prompt on reconnect:** a key in your ssh agent (the macOS Keychain), or
  a ControlMaster connection. `twr speak`'s first connection runs in your terminal and may ask
  about the host key or a passphrase; its keys start once it is connected. Reconnects run with `BatchMode=yes` and retry with backoff
  (up to a minute). A server that asks for a code on every connection needs you at each
  reconnect.
- **What crosses the network:** the messages' text, a few KB each, inside SSH, plus small
  control and status lines. No audio crosses the network.
- **Where it plays:** the server plays nothing. A server without a sound card works the same.

## Engines and settings

`[speech]` in the config of the machine you listen on (the hub reads none of it):

```toml
[speech]
engine = "auto"          # auto | say | avspeech | spd | command
voice = ""               # the engine's voice; empty: the system's default. "kokoro/af_heart":
                         # one of twr's own (`twr voices list`)
voices = {}              # a voice per language: { en = "Ava (Premium)", es = "kokoro/ef_dora" }
espeak = ""              # the espeak-ng program for Kokoro and Piper; empty: espeak-ng on PATH
rate = 0                 # words per minute (80-500); 0: the engine's default
volume = 1.0             # 0.0-1.0 (avspeech, spd)
read = ["replies", "commentary"]   # and "attention": hear when something needs you
turn_from = "all"        # all | mine
code = "announce"        # announce | read | skip
paths = "short"          # short | full
catchup_secs = 120
local = "auto"           # the TUI speaks by itself: auto (on your own machine) | on | off
command = []             # engine = "command": a program and its arguments, no shell
```

| Engine | Where | Notes |
|---|---|---|
| `auto` | macOS, Linux (the default) | `say` on macOS, `spd` on Linux when `spd-say` is installed, and [twr's own voices](#twrs-own-voices) for a voice named `<model>/<voice>`: each sentence goes to the one its voice belongs to |
| `say` | macOS (the default there) | macOS's `say`, the text on its stdin, `-v` for the voice and `-r` for the rate. Pause restarts the sentence. Checked from `say`'s documentation, not yet on a real Mac by twr's tests |
| `avspeech` | macOS | AVSpeechSynthesizer in-process: pauses mid-sentence, volume. Not yet run on a real Mac; opt in with `engine = "avspeech"` |
| `spd` | Linux (the default when `spd-say` is installed) | speech-dispatcher's `spd-say`, the text on its stdin. The voice depends on its output module, often espeak-ng. Install speech-dispatcher from your distribution |
| `command` | anywhere | your program, run without a shell, each sentence (up to 300 characters) on its stdin; stopping ends its process group. For Piper, espeak-ng, or a hosted voice through your own script |

`say`, `spd-say` and your `command` are each started by a guard of their own (`twr speech
guard`, a hidden subcommand of the same `twr`), the program's parent, in a process group of
the program's own (the guard stays out of it). The guard is the only process of twr's that
signals anything of a sentence, and it signals only that group, while the program, its own
child, is not reaped yet: no other process can take the group's id over while the pid that
made it is held, so a signal can never reach a process that took a recycled id. The speaker
signals nothing; it tells the guard to stop (a line on a socket only the two of them have).

- **Said to its end** (or failed): as the program exits, before it is reaped, the guard kills
  what it left in its group (a `command` that starts a player in the background and exits
  doesn't leave it playing), reaps it, and tells the speaker how it ended (the speaker reads
  its error and status as if it ran the program itself).
- **Stopped** (a stop, a skip, a quit), or **the speaker gone** while it speaks, however it
  ends (even killed with SIGKILL, which skips its own cleanup: the guard sees its end of the
  socket close): the guard kills the program's group (SIGKILL), waits (at most a second)
  until the program exits, kills what is left of the group, reaps it, then, for `spd`, runs
  `spd-say -C` (at most a second; speech-dispatcher, not `spd-say`, plays the text). The
  program is gone before the cancel, so it can't hand speech-dispatcher its text after it. No
  voice outlives its speaker.

Once it reaped the program the guard only checks the group (signal 0, which delivers
nothing), never signals it: nothing proves the id is still that group's then. It waits (at
most 5 seconds) until the group is empty, and says its outcome: `confirmed`, or
`unconfirmed` when something stayed (a process that can't be killed, a zombie its parent does
not reap, one it may not signal) or the dispatcher cancel failed or timed out. What leaves
the group escapes tracking. A daemon such as speech-dispatcher can keep playing until
`spd-say -C` cancels it. Keep a `command` player in its process group. The guard ignores SIGTERM, SIGINT, SIGHUP, SIGQUIT and SIGXFSZ (the
program gets them at their default), so a stop of the speaker's terminal or group leaves it to
finish, and a write past a file size limit fails rather than killing it. It puts SIGCHLD back at
its default whatever it inherited (ignored, the system would reap its program for it), and it
never signals a program whose end it could not wait for: that sentence is `unconfirmed`.

A speaker's own stop and quit tell each guard of a sentence still under way to stop, and wait
(at most a second) for every guard's outcome, whatever the engine, also after a sentence said
to its end (whose group may not be empty yet); then, for `spd`, the speaker runs its own
`spd-say -C`. Its `silenced` is true once every stopped or ended sentence is confirmed gone.
A sentence whose guard failed to confirm it can be recovered if a signal-0 check finds its
recorded process group gone before the speaker's own dispatcher cancel succeeds. The speaker
reports that it may still be speaking while any sentence remains unconfirmed. The programs and their guards get neither the speaker's stdout nor its
stderr, so a program that reads those sees them end with the speaker.
`avspeech` and twr's own voices play inside the speaker and stop with it.

#### Silence

With `spd`, the guard's `spd-say -C` can take a moment (up to a few seconds) after a speaker
is killed, and speech-dispatcher keeps speaking until it is done. A program that needs to
know the machine is quiet before it listens runs `twr speech silence --engine <engine>
--speaker <instance>` on the speaker's machine, with the `engine` and `instance` the
speaker's first `--control stdio` line named, once the speaker is gone. It signals nothing:

1. it checks `<data dir>/speech-live/<instance>/alive`. The speaker takes an exclusive
   `flock` before announcing its instance ID on the first `--control stdio` line and
   holds it until exit. The descriptor is close-on-exec, so guards and their programs
   cannot keep the speaker's lock alive. A held lock leaves silence unconfirmed even
   when the speaker has no sentence records. Silence and the speaker-directory sweep
   leave a live speaker's directory in place. Silence can proceed once the lock is free
   or the directory is absent. Older speakers may have a directory without an `alive` file.
   It then waits for the speaker's guards and reads their outcomes. The speaker tracks them
   in the same directory, one file per sentence, which only the sentence's guard holds locked (`flock`, exclusive), as long as it
   lives (the program and what it starts, speech-dispatcher included, never get the lock).
   The file is a log of one-line records. Only complete lines count. The speaker
   records the engine name and `new` (under another name, renamed once it is written and locked, so it is
   never seen empty), the guard adds `started` before it starts the program (one that can't
   write it starts nothing: the sentence is not played, and its error says why), records the
   program's process group ID after it starts, and writes its outcome (`confirmed` or
   `unconfirmed`) before it exits and releases the lock. A free file that says `confirmed`
   or `new` (no guard started a program for it) is over
   and removed; one that says anything else (`unconfirmed`, `started` from a guard killed
   before it could say or that could not write its outcome, or nothing that reads as a
   record, an empty file included) starts out unconfirmed. A held or unreadable
   temporary `*.new` file also leaves silence unconfirmed. For a free `started` or
   `unconfirmed` entry with a recorded process group ID, silence checks the group with
   signal 0, which delivers nothing. Only a response of `ESRCH` (no such group) confirms
   that the group is gone. A still-present or reused group ID keeps the entry unconfirmed.
   Silence recovers only entries for the named engine. Unresolved entries for every
   engine still keep the speaker unconfirmed. Legacy entries without an engine require
   a successful dispatcher cancel and a directory with no evidence of another engine.
   Silence takes a shared lock so concurrent checks can read the same entry.
   Tracking retains unresolved records until they are confirmed or recovered. It
   refuses new playback at 16 records for one speaker or 512 across speakers in the
   data directory, including records held by live guards. The error points to
   `twr speech silence --all` to clear recoverable records and find those that need
   attention. Admission can also refuse a sentence if another process holds the tracking
   lock for more than 250 ms.
   A sentence whose file can't be made is not played (its error says why), so a speaker that
   played something has its files;
2. then it stops what that engine may still be playing outside a speaker: for `spd`,
   `spd-say -C` (from `PATH`), waited for; `say`, `command`, `avspeech` and `neural` have
   nothing left once their programs are gone (or they played inside the speaker). Entries
   recovered by the group check are removed after any required dispatcher cancel succeeds;
3. it exits 0 once the guards and the cancel are done and all entries are confirmed. It removes the tracking directory once empty.

It takes at most 3 seconds (2 for the guards, the rest for the cancel), and exits non-zero
with why when it can't confirm it: a sentence of the speaker not confirmed gone (its guard
still running after its 2 seconds, or it said so: the cancel runs all the same), `spd-say`
missing, failing, or not finishing, or an `--speaker` that is not an instance id. Without
`--speaker` (a speaker of an older `twr` names no instance) step 1 is skipped: the speaker's
guards do their part, but the exit does not wait for them. Without `--engine`, it takes
the engine `[speech]` names (`spd`, or `auto` on Linux with `spd-say` installed, is `spd`'s;
`spd` without `spd-say` is not confirmed). It needs no hub. `spd-say -C` cancels every
program's speech on the machine (another speaker's, a screen reader's), so a driver runs it
only for a speaker that may have played something.

Run `twr speech silence --all` to recover records across speakers, including instances
whose IDs were lost after a restart. It checks free records for gone process groups and
runs one dispatcher cancel if any eligible dispatcher records need it. This also
recovers legacy records without an engine name when the speaker directory contains
only legacy or `spd` records.
`--all` exits non-zero and prints the paths and reasons for records that remain,
including held records and held `alive` locks. Re-run it once the active speakers and their
guards have stopped.

To list speaker IDs, run `ls -1 "<data dir>/speech-live"` with the actual data directory
substituted. Each 32-digit lowercase hexadecimal directory name is a speaker ID.
The data directory is `$TWR_HOME/data` if set, otherwise `$XDG_DATA_HOME/twr` or
`~/.local/share/twr` by default. Deleting a record by hand discards the evidence used to
confirm silence. Remove only the specific reported file, and only after independently
confirming that its speaker and guard have exited, the original playback and any child
processes are gone, and any speech-dispatcher queue they could have left has been
cancelled. A reused process group ID cannot establish those facts. If you cannot
establish them while the machine is running, reboot and confirm the old playback and
dispatcher queue are gone before removing the record.

The desktop app's voice mode (`DesktopVoice`) decides `silenced` before it says its speaker
ended (`running: false`), and listens only once that is true:

- a speaker no hub ever attached (it ended by itself before, or stood by for another speaker
  of the machine) played nothing: its end is said at once, without `silenced`, and nothing is
  run;
- a clean quit (told to, in time, exit 0): `silenced` is its `stopped` line's. Without that
  line, `twr speech silence --engine <engine> --speaker <instance>` runs (`--speaker` only
  when its first line named an instance), and without an engine named either, `silenced` is
  false;
- any other end (SIGTERM or SIGKILL after it did not quit in time, a crash, an exit it was not
  told to make): `twr speech silence --engine <engine> --speaker <instance>` runs (false when
  it fails, takes more than 5 seconds, or no engine was named).

### macOS's voices

`twr voices list` shows the voices `say` has, the best first: **Premium** and **Enhanced**
ones sound far better than the default ones, and are downloaded in System Settings →
Accessibility → Spoken Content → System voice → Manage Voices (a few hundred MB each).
Then name one: `voice = "Ava (Premium)"`, or `/read voice Ava (Premium)`. Siri's voices
can't be named; `say` uses one only as the system's own voice, with `voice` empty.

### twr's own voices

Neural voices that run on the machine's CPU, downloaded once with `twr voices install`:

| Model | Voices | Download | Notes |
|---|---|---|---|
| `kokoro` | English (US, UK), Spanish: `kokoro/af_heart`, `af_bella`, `am_michael`, `bf_emma`, `ef_dora`, `em_alex`, … | 350 MB | the most natural; needs a recent CPU (it makes a second of speech in a quarter of a second on an Apple M-series chip with four threads) and about 800 MB of memory while it speaks |
| `supertonic` | `supertonic/F1`-`F5`, `M1`-`M5`, each in English and Spanish | 129 MB | twice as fast as Kokoro; its model's licence (OpenRAIL-M) forbids some uses, such as impersonating someone |
| `piper-en`, `piper-es` | `piper-en/lessac`, `piper-es/claude` (Mexican Spanish) | 67 MB each | runs on any machine, sounds more synthetic |

```sh
twr voices list                        # this machine's and twr's voices, installed or not
twr voices install kokoro              # download, check, and time it on this machine
twr voices try kokoro/ef_dora          # hear it ("Hola. Así sueno…"); or say your own text
twr voices try kokoro/af_heart "Hi" --out hi.wav
```

- **What is downloaded.** Each model is one archive of sherpa-onnx's `tts-models` release on
  GitHub, pinned by its size and SHA-256; twr checks both as it downloads, and keeps nothing
  that differs. It unpacks it with the system's `tar` into twr's data directory
  (`speech/<model>`), keeps only the model's files and licence, and replaces an older copy in
  one step.
- **Speed.** Installing times the model on this machine: `twr voices list` says whether it
  keeps up with playback (it makes speech in under 0.6 of the time it plays) or is slow here.
  A slow model still works, but may pause between sentences.
- **espeak-ng.** Kokoro and Piper read phonemes, which the `espeak-ng` program spells out for
  them (GPL; twr runs it, never links it): `brew install espeak-ng`, `pacman -S espeak-ng`, or
  `apt install espeak-ng`. Supertonic needs nothing.
- **Playing.** twr plays its voices itself, on the default output device (CoreAudio, or ALSA
  on Linux, which PipeWire and PulseAudio serve): a message's sentences follow each other with
  no gap, and pause stops mid-word.
- **Builds.** twr's own voices are the `neural` feature of `twr-cli`, on by default: building
  twr on Linux needs ALSA's headers (`alsa-lib` on Arch, `libasound2-dev` on Debian and
  Ubuntu). The static Linux binaries of the release are built without it
  (`--no-default-features`); install twr from source there for these voices.

### A voice per language

`voices` gives each language twr tells apart (English, `en`, and Spanish, `es`) its own voice;
a message is read with the voice of its language, told from its words, and any other (too
short, or mixed) with `voice`. `twr speak --voice-for es=kokoro/ef_dora` does the same for one
speaker. A macOS voice and one of twr's can share the work:

```toml
[speech]
voice = "Ava (Premium)"
voices = { en = "Ava (Premium)", es = "kokoro/ef_dora" }
```

A speaker that is running reads with a voice chosen meanwhile from its next sentence on: each
one looks at `[speech] voice` and `voices` again once a second, when the config file has
changed. `twr speak --voice` and `--voice-for` still beat them, and a voice set with `/read
voice` beats `voice` (not `voices`), as it does at start.

### Choosing a voice in the apps

In the desktop app, **Settings › Voice › Read-aloud voice** has a picker for English and one for
Spanish: this computer's voices (on a Mac, its Premium and Enhanced ones first; **Get more Mac
voices…** opens System Settings › Accessibility › Spoken Content) and twr's natural voices.
**Preview** says a sentence with the voice (`twr voices try`). Choosing a natural voice that
isn't downloaded offers its download, with its progress, and saves the choice once it is
installed; a note says what a voice still needs (espeak-ng) or that this computer is too slow
for it. The list marks the best voice ready, else Kokoro to download, as (recommended).
The choice is `[speech] voice` (the English choice, else the Spanish one) and `voices` in this
computer's config, written in place: every other line stays. A `[speech.voices]` table of its
own, or a `voices` value over several lines, is left alone, and the app says to edit it in
Settings › Advanced › Config file.

The phone apps have the same section for the phone's speaker: [mobile.md](mobile.md#voices).
The TUI has `/read voice <name>` for every speaker at once; a voice per language there is
`[speech] voices`, which its own speaker follows as you save it.

macOS's documentation doesn't say whether its ordinary voices work offline. With the `command`
engine, the text goes wherever your program sends it: a hosted voice gets every word of the
conversation.

Windows isn't supported. A phone can't run `twr speak`; the iOS and Android apps' voice mode has
the mobile gateway run a speaker for the phone, which speaks with the phone's own voices or
with twr's natural voices made on the hub's computer ([mobile.md](mobile.md#voices)). On Android, Termux can also read the plain feed (below) with
`termux-tts-speak`.

## The feed, for your own reader

`twr speech feed --text` on the hub's machine prints each new message's sentences, one per
line, as they're said, and nothing else. With `--attention` it also prints each announcement
(`api needs your permission`) as a line when it is made. It is a public interface: pipe it
into anything that reads lines.

```
ssh myserver twr speech feed --text | while IFS= read -r line; do printf '%s\n' "$line" | my-tts; done
```

Each line is plain text, at most 300 characters, with no control characters. With
`--all-workspaces` (every workspace of that machine, rather than the current one or `-w`'s),
each line starts with `<workspace>: `. It counts
as a speaker with live mode always on; messages asked for with `/read N` are printed too, but
no control (`/read stop` and the rest) reaches it. Pass the text to your program on its stdin or as one argument, never through a
shell's `eval` or `sh -c "...$line..."`: the text is the orchestrator's, and the orchestrator
writes what its agents read.

`twr speech feed` without `--text` speaks the speaker protocol `twr speak --ssh` uses
([SKILL.md](../SKILL.md), `speech.*`). A followed answer's pieces are printed as they come.

### Following a turn, for a program

`speech.request` takes, besides `thread`, `seq`, `last` and `speaker`:

- `follow: true`: read the answer of a turn as it is written;
- `turn`: which turn (one that has not started yet is waited for, two minutes at most); else
  the turn of the event `seq`, else the thread's turn running now, else its last one;
- `after` is an optional non-negative event sequence with `follow`. An answer item that
  began at or before `after` is deferred until its final. If its final has a
  sequence greater than `after`, the hub reads the whole final. Finals at or before `after`
  are skipped, including later copies of an already finalized item. This applies to running
  and completed turns. Omit `after` to read from the start. Hubs that support it list
  `"follow-after"` in `speech.status`'s `features`.
- `attachment`: only the speaker of this registration (the `attachment` of its `attached`
  line), never another speaker of the same device. Once it is gone (it detached, quit, or
  was replaced, a reconnect included) the request fails with `not_found` ("the speaker is
  gone …") and nothing is read anywhere, also when it went while the request was being sent.
  `speech.control` takes it too, the same way. A hub that takes it lists `"attachment"` in
  `speech.status`'s `features`; an older one refuses the field (`unknown field`).

The answer says what happens:

| Field | Meaning |
|---|---|
| `following: true` | the turn is running: the hub reads its answer by itself as it comes; nothing more to ask for it |
| `following: false` | the turn had ended: `count` messages of its answer (Codex's final answer, else its last text) were sent now, as `seq` would. The newest messages that fit within 64 messages and 256 KiB of UTF-8 text are sent in order, with a cut-short notice if any were omitted |
| `streaming` | following, and the runtime marks its answer as it streams (Codex): read from its first sentence. `false`: read once the turn ends |
| `turn` | the turn followed |

A turn never read aloud is refused as a message of it is (`… is not read aloud …`). A hub that
can follow lists `"follow"` in `speech.status`'s `features` (and names its `workspace`, the
id the speaker's `attached` line gives); an older one refuses the `follow`
field (`unknown field`), and the program then asks for the stored answer by `seq` as before.
Requests without `follow` are answered as before. While following, the hub can buffer
up to 32 answer items at a time. If another tagged answer arrives while the buffers are
full, the hub reads that item whole when its final text arrives.

The speaker gets a follow as items of its stream: `{"item":"follow","thread","turn","batch"}`
as the hub takes the request, before anything else the hub sends that speaker after it (stop,
empty the queue, read this next; a live message of the turn coming later is not read), then
`{"item":"part","batch","n","seq","text","end"}` for each piece of message `n` of the turn's
answer (`end` with its last; `truncated` when it is cut short, `drop` when the user took the
turn back), then `{"item":"follow_end","batch"}` once the follow is over (the turn ended, was
taken back or is not read, its thread stopped, or two minutes passed without it starting, an
hour of following at most); none comes after a stop or another request ended it. A speaker
that had no room for a part in time (it reads its stream slowly) gets nothing more of the
follow but this end, as soon as it has room; so does one that had no room for the request
or stop that replaced the follow. Its speaker reports `following` in `speech.state`
until then, and `stopped_follow` (the follow's batch) once it ended there before its end came
by anything but this hub: the user stopped it on the speaker itself, another workspace's hub
sent the same speaker a request, a follow or a stop, the engine failed, or the playback
backlog overflowed. The hub sends it nothing more of it (`speech.status` never shows it).
A speaker older than follows skips them.

The speaker keeps up to 64 follow messages and 256 KiB of UTF-8 utterance text, including
the current message. If another part would exceed either limit, the speaker finishes the
buffered text in order, says "message cut short; the rest is on screen", and ignores later
parts of that follow. An individual item that goes 120 seconds without a part also ends
with the cut-short notice, even if other items in the turn are still streaming.

How long a program waits for `following` to go false: a follow reads a turn for an hour at
most (`FOLLOW_MAX_SECS`, from the request), then the speaker says what came of it. A turn of a
runtime that says its reply only at the turn's end (Claude Code, and the others but Codex)
sends nothing until then, so a quiet follow is not a stuck one. A program with a shorter limit
(a voice mode that gives up after ten minutes) sends `stop` to that speaker when it gives up,
which ends the follow there at once.

## Who can make it speak

Only you:

- **Your clients only.** The hub's `speech.*` methods answer the TUI, the CLI and speakers on
  your socket, and refuse the orchestrator and every agent. An agent can't start, stop or
  aim speech.
- **Only the conversation's text.** No method says a text it is given: a speaker reads
  messages from the log, by thread and position. Nothing an agent sends can make your laptop
  say something the conversation doesn't hold. Announcements are the hub's own fixed
  sentences; the only word in them that comes from elsewhere is the thread's name.
- **Nothing recorded.** Speech adds nothing to the event log. The speakers and what they play
  are kept in the hub's memory.

See [security-model.md](security-model.md#reading-aloud).
