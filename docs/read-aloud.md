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

## Optional cloud voices on desktop

In **Settings → Voice → Cloud replies**, choose ElevenLabs Flash v2.5, Gemini
3.8 Flash TTS or Grok Voice. Pick an English and a Spanish voice. Enter a
text-to-speech API key or choose the matching dictation key saved in this app.
**Preview** sends a fixed sample sentence. **Enable cloud replies** saves the
choice using the device’s encrypted storage. Both operations may incur API charges.

For ElevenLabs, **My Voices ID** accepts a 20-character voice ID from
**My Voices → ⋯ → Copy voice ID**. Choose a voice your account can use through the API.
The built-in presets are [Voice Library voices](https://elevenlabs.io/docs/overview/capabilities/voices).
If a preview reports **HTTP 402** and a paid plan requirement, check the plan for
that voice or choose a different provider. Changing key permissions alone will not
grant paid features. A preview can test access before you save a key.

With this option on, the desktop speaker sends the text of messages it reads,
including live reading, commentary and requested history, to that provider in
short chunks. The text may contain private information. Announcements, workspace
labels, approval read-backs and briefings keep their existing playback path.
The TUI, standalone speakers and phones keep their own settings. Stop cancels a
pending request but cannot recall text the provider received. A failure before
playback starts uses the local voice. An interrupted chunk is never replayed
automatically. Returning to local voices removes the reply settings and any
separate reply key while retaining the dictation key.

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
- a link in the prose reads as its text ("I checked Longvie and it's open" for `I checked [Longvie](https://…) and it's open`); a link that is only a reference is not read: a parenthesis of links (`(see [docs](https://…))`), or the links that end a paragraph or list item after its last sentence, with a lead word if any (`Done. [PR](https://…)`, `Source: [X](https://…)`, a list of links); a bare URL (`https://…`, `www.…`) is never read;
- inline code reads as itself when it is short, else as "code";
- a code block is announced ("code block, 12 lines, rust");
- a table is read row by row;
- a path of three parts or more reads as its last two and its line: "src/app.rs, line 120";
- control characters, invisible characters, emoji and box drawing are dropped.

No model rewrites anything.

Speech uses chunks of up to 300 characters. When the first sentence exceeds 80 characters,
the first chunk can end at a clause with at least 12 characters on either side. The cut
keeps numbers, quoted or bracketed text, code, URLs and paths together. Shorter chunks let
local neural voices start playback sooner.

### As it is written

Voice mode can ask the hub to follow a turn with `speech.request` and `follow: true`.
Codex marks final answers as it streams them. The speaker reads complete sentences or
blocks, waiting for open markup and code blocks to close. When a final arrives, it reads only
the remainder. If the stored text diverges from the spoken prefix, the speaker says
"message cut short; the rest is on screen".

For runtimes without phase information, the speaker reads the last final text at successful
turn completion, provided it came after the last tool call or result. Commentary,
maintenance turns and withdrawn turns are silent. A running follow ends with the turn.
A new follow of a completed turn can also read qualifying finals stored after it ended.

Claude Code is one of those. Its text streams, but nothing in it says whether it is the
answer until it has all arrived: a model message often has text and then a tool call, and only
the message's end (`stop_reason`) tells the two apart, after the last word. Even
`end_turn` is not final, as a Stop hook can send the turn on. Reading its text as it streams
would read commentary as the answer, so it is read once the turn ends.

Stop ends a follow, skip drops the rest of the current message, and pause works as for
other messages. A targeted follow affects only the speaker it reaches. With live reading
on, follow takes over playback of that turn's reply so it is read once. See
[the follow protocol](#following-a-turn-for-a-program) for targeting and limits.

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

In the **local desktop app**, the speaker button in the voice dock (among its tools in the
message box, [voice.md](voice.md)) toggles automatic reading for this computer and workspace. Its highlighted speaker means on; the
crossed-out speaker means off. The tooltip names the state and scope. It follows the saved
live setting and changes made through `/read` or voice mode, including when the local TUI's
speaker is doing the speaking. Opening a local desktop conversation attaches the speaker
with its saved live setting. Turning it off stops the current automatic reply and drops
queued automatic replies for this workspace; explicit `/read` requests and other workspaces
keep their existing behavior. Turning it on reads new replies under the usual speech rules.

While a reply is read, the dock's row in the message box shows its sentence and is a
**Quiet** button, as is its orb beside Send (Space quiets too, outside a field or control):
it stops the reading as "stop" does. Each reply's ▶ (**Read message aloud**) asks to hear
it; while this device reads that reply, its ▶ is a ■ (**Stop reading message aloud**) that
quiets it the same way, and it is a ▶ again once the reading ends, is stopped or moves to
another message. Only the reply being read shows ■. The
button is also available in deep dives: it still controls the **orchestrator's** replies,
not automatic reading of worker messages. Use `/read N` to hear a worker on demand. Playback
pause remains independent of the live setting. A disconnected or unavailable speaker shows
an unknown state instead of claiming live mode is off; reconnecting reads the actual setting.
The button needs no microphone or speech recognition model. Phones don't offer it (their
speaker turns live reading on as it starts).

When the desktop app shows a **remote hub**, the button and the rest of reading aloud work the
same, on this computer: the hub's gateway runs a speaker for the app, which says each sentence
here with this computer's read-aloud voice ([voice.md](voice.md#where-it-plays)). A
message's play button, `/read N` and `/read stop` without `on <speaker>`, Quiet and the
button itself name that speaker (its `attachment`, else its device id), so the hub
machine's own speakers don't play them; `on <speaker>` still reaches the speaker named. With
the gateway of an older `twr`, nothing is read aloud and the app says to update twr on the
hub's computer.

### Highlighting

In the desktop and phone apps, the sentence being read is highlighted in the conversation:
a tinted background with an underline in the accent colour (not colour alone), in the light,
dark and Omarchy themes. Browsers without the CSS Custom Highlight API mark the paragraph or
list item instead, with a bar at its start. The dock shows the same sentence in quotes, and
the phone's hands-free sheet in large type; a briefing's line read aloud is underlined the
same way.

The speaker says what it reads: the message by its thread and event, which of its utterances
(`chunk` of `of`), and that utterance's words. The app finds the message in the conversation
by its ids (the orchestrator's, or in a dive the worker's that `/read N` reads there), then
those words in the message's text as shown, in reading order: after the previous
utterance's, case, punctuation and the words of a link aside, with a word or two said
differently tolerated. Code blocks, buttons and status lines are not searched, as they are
not read. A message scrolled out of a long conversation and back goes on where the reading
is. When the words can't be found surely (a sentence of a collapsed long message that isn't
shown, the same sentence twice and none after the last, or twice in a message that came into
view after its reading began, a message not loaded), nothing is highlighted: never a wrong
sentence. A phone gateway older than this release says
only the words; the app then looks for them in the last few replies and highlights only one
that has them alone.

The page follows the reading only while you follow it: if the conversation is at its bottom
when reading starts, the highlighted sentence is scrolled into view (instantly with reduced
motion); scrolling up yourself stops that until reading ends. Each sentence changes only the
message's highlight, not the conversation, so long conversations don't redraw as it reads.
Reading ends, is quieted or stopped: the highlight goes.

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
  `"reading":{"thread":"<thread id>","seq":<n>,"chunk":<i>,"of":<n>,"text":"…"}`, the
  message of that workspace being said (or paused in; a followed answer's message by the seq
  its latest piece came with), absent when none is (idle, between two messages, an
  announcement being said): `chunk` is which of its `of` utterances (1-based; a workspace's
  name said before a message is one), and `text` that utterance's words as said, absent while
  a followed answer waits for its next piece. `text` is only on this line, for the program
  that started the speaker (an app highlighting it: [above](#highlighting)), never sent to or
  taken from a hub. An older `twr` has ids only; and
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

`twr speak --request-only` plays requests and follows that name it by attachment, device
or speaker name. For each attachment and reconnect, live reading stays off. It receives
no feed, catch-up or announcements, ignores live controls and leaves the saved live setting
and watermarks alone. `--announce` is incompatible with this mode.

The `attached` and `state` lines include `"request_only":true`. An older hub refuses the
attachment with `unknown field`. Update twr and restart that hub to use this mode.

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

A guard starts each `say`, `spd-say` or `command` utterance in its own process group.
The guard alone signals that group while it still owns the unreaped child. After reaping
it, the guard uses signal 0 to check whether the group is gone. This prevents cleanup
from signalling a different process group that reused the ID. Keep `command` players
inside the group so the guard can stop them.

A stop or loss of the speaker's connection to its guard triggers group cleanup, even if
the speaker was killed. For `spd`, the guard runs `spd-say -C` after stopping its child so
that child cannot submit more speech after cancellation. AVSpeech and twr's neural
voices play in the speaker process. A stopped or ended utterance stays unconfirmed if
its guard cannot verify that its group is gone or that its dispatcher cancel succeeded.

#### Silence

A driver that needs quiet before listening waits for `"silenced":true` on the speaker's
`stopped` line. After an unclean exit or a missing `stopped` line, it can run
`twr speech silence --engine <engine> --speaker <instance>` with the engine and instance
from the first `--control stdio` line. The desktop app runs this fallback for a speaker
that was attached and treats an unavailable engine, failure or a five-second timeout
as unconfirmed.

Each instance has a directory under `<data dir>/speech-live`. The speaker holds the
`alive` lock until it exits. Each external utterance has a separate record locked by
its guard during playback. Free records are removed once they confirm that playback
ended or never started. Held or unreadable records keep silence unconfirmed. Legacy
speaker directories may lack the `alive` file.

After the speaker exits, scoped silence waits up to two seconds for guards and uses
the rest of its three-second budget for any required dispatcher cancel. Free records
with a valid, gone process group can be recovered for the named engine. For `spd` this
also requires a successful `spd-say -C` from `PATH`. Legacy records without an engine
require the same cancel and a directory with no evidence of a different engine.
Unresolved records for any engine cause a nonzero exit. With no `--speaker`, the
command skips record checks. With no `--engine`, it uses `[speech]`, including `spd`
for `auto` on Linux when `spd-say` is available. The cancel affects all speech-dispatcher
clients on the machine.

Tracking retains unresolved records and refuses new playback when it cannot publish
a record or reaches 16 records for one speaker or 512 across speakers. Held records
count toward both limits. Admission can also fail after waiting 250 ms for its lock.

Run `twr speech silence --all` to recover eligible records across speakers, including
ones whose IDs were lost. It runs one dispatcher cancel for all eligible dispatcher
records and reports the paths and reasons of any unresolved records. Try again after
active speakers and guards have stopped.

Speaker IDs are the 32-digit lowercase hexadecimal names in `<data dir>/speech-live`.
The data directory is `$TWR_HOME/data` if set, otherwise `$XDG_DATA_HOME/twr` or
`~/.local/share/twr` by default. Before removing a reported record by hand, verify that
its speaker, guard and all playback processes have exited and that any dispatcher queue
they left has been cancelled. If you cannot establish this while the machine is running,
reboot and confirm the old playback and dispatcher queue are gone.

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

`speech.request` with `follow: true` reads a turn's answer. Set `turn` explicitly, use
`seq` to select the turn of an event, or omit both to select the running or latest turn.
A future turn has up to two minutes to start.

- `after` is an optional non-negative event sequence. An item begun at or before it
  waits for its final and is read whole if the final is later than `after`. Earlier
  finals and copies of items already finalized are skipped. This applies to running
  and completed turns. Support is advertised as `"follow-after"` in `speech.status`.
- `attachment` targets one registration from the speaker's `attached` line. If the
  registration is gone or replaced during delivery, the request returns `not_found`.
  `speech.control` accepts the same target. Support is advertised as `"attachment"`.

A running turn returns `following: true`. Its `streaming` field is true for Codex.
A completed turn returns `following: false` and the `count` of stored answers sent,
up to 64 messages and 256 KiB of UTF-8 text. Omitted answers trigger a cut-short
notice. Both responses report `turn`. A hub with follow support advertises `"follow"`
and its workspace in `speech.status`. Older hubs reject unsupported fields with
`unknown field`, so callers can request a stored message by `seq` instead.

A running follow sends `follow {thread, turn, batch}` to take over playback, then
`part {batch, n, seq, text, end}` for each piece. A part can be `truncated` or can
carry `drop` to discard a withdrawn answer. The hub sends `follow_end {batch}` when
the follow ends, including after backpressure clears for speakers that fell behind.
A later request or stop supersedes the follow for the speakers it reaches. A speaker
that ends the follow locally reports its batch in `stopped_follow` on `speech.state`.
Older speakers skip follow items.

The hub buffers up to 32 answer items and reads further tagged answers whole when
their finals arrive. Each follow lasts at most one hour. The speaker keeps up to
64 follow messages and 256 KiB of UTF-8 text. If the playback backlog exceeds those
limits, it plays the buffered text, announces the cut, and ignores later parts.
An item that goes 120 seconds without a part also ends with the cut-short notice.
Clients can wait for `following` to go false or send a targeted `stop` at their own deadline.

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
