# Voice mode

Talk to the orchestrator and hear its replies, in the desktop app and on iOS and Android. The
device you talk to turns speech into text. Ordinary microphone input fills the message box
for you to edit and send; hands-free conversation sends each utterance automatically to the
orchestrator and reads its replies aloud ([read-aloud.md](read-aloud.md)) on that same device.

Voice lives in the **voice dock**, folded into the message box on the desktop and on a
tablet: its microphone (the orb) sits right before **Send**, its tools after Upload, and a
row in the box's top line, beside **To:**, says what voice is doing while something goes on
(on a tablet, at the box's foot), so the box keeps its size and place. A phone shows it as
the **Talk row** in place of the message box until you pick **⌨ Type** ([on a
phone](#on-a-phone)). Each state has a shape of its own on the orb, so it reads without
colour (and without motion, under reduced motion), and its words in the row:

| State | The dock shows |
|---|---|
| Idle | the hollow orb only; its tooltip says "Dictate a message (click, or hold)" with the shortcut and "⌘⇧L hands-free" (`Ctrl+Shift+L` on Linux; on a phone, what a tap does) |
| Listening | a ring that follows your voice, and what it hears so far; a tap stops it |
| Thinking | "Transcribing", "Sending to orchestrator", then "Thinking · Sent “…”" until a reply starts |
| Speaking | the sentence being read; the row and the orb are **Quiet** buttons, and Space quiets too |
| Confirming | an amber ring, "Waiting for confirmation", "Listening for “confirm allow” or “never mind”", a countdown and **Never mind** |

Confirming is the one way a spoken answer can answer a request: the hub reads the request
back and waits for a two-word confirmation ([below](#confirming-a-spoken-answer)). It only
happens on a device where **Spoken approvals** is turned on (Settings › Voice, or the dock's
Voice settings), which it is not by default. The tools after Upload are **Catch me up** and
**What needs me** ([briefings](#briefings)), **Hands-free**, on the local desktop app the
[read-aloud](read-aloud.md) control, and **Voice settings** (Voice and speed…, and on a
computer Listen while speaking), as icons, each named for a screen reader and in its tooltip.
Every one is a button and has a key path; in a narrow window the box's bottom row wraps, Send
and the orb at its end.

- **Dictation (push to talk):** click the dock's microphone, talk, and click again to
  transcribe. Or hold it down while you talk and let go. Text is appended to the current
  conversation's draft, preserving anything typed while recognition was running. The editor
  receives focus with the caret at the end; edit the text and explicitly press **Send** (or
  Enter on desktop). `Cmd-Shift-Space` (`Ctrl-Shift-Space` on Linux) toggles recording too.
  **Cancel dictation** drops a recording or pending recognition. Silence and errors leave
  the draft intact. Switching conversations or workspaces, leaving the composer, losing the
  connection or losing permission cancels capture and drops late results. There is no idle
  ready popup: recording, recognition and errors appear in the dock and disappear when
  finished or dismissed. Downloading a missing model also needs no success dialog.
- **Hands-free conversation:** **Hands-free** in the dock (`Cmd-Shift-L`, or **Start
  Hands-Free** in the menu bar or tray menu, which brings the window forward) listens until
  you stop it.
  Each thing you say is one message, sent once you pause for two seconds (`[voice] pause_ms`),
  so a pause to think mid-sentence doesn't send half of it. The orchestrator's replies are read
  aloud as they come, and it stops listening while they are (below). Each new hands-free
  session turns live reading on, unless a screen reader is running (below). Turning it off
  with the dock's read-aloud control during a session leaves listening and automatic sending
  active; the next session turns reading on again.

Desktop speech uses a local recognizer by default. The hub receives text only.

### Optional cloud dictation on desktop

For higher push-to-talk accuracy, open **Settings → Voice → Cloud dictation**.
Choose a provider, paste its API key and click **Save key and enable**. We recommend
**ElevenLabs Scribe v2**. In a test with 78 synthetic English, Spanish and mixed commands
and the same 13 public vocabulary terms, Scribe matched 69 normalized transcripts exactly.
Gemini Transcribe 1 matched 66, Grok Voice Transcribe 2.0 matched 64 and local Whisper
Turbo matched 62. Your voice, microphone and vocabulary can change these results.

The setting is off by default. TWR encrypts one key on this computer using the system
keychain. The first dictation checks provider access. A new key replaces the previous
one. **Turn off and delete key** removes it from this app. Dilo has a separate setting.

After you finish a push-to-talk recording, TWR sends the whole recording and fixed public
vocabulary directly to the provider. Usage charges and provider data policies apply.
Cancel before release to prevent upload. After upload, cancellation drops the result
but cannot recall the audio. TWR never attaches private hints, saved spellings or thread
names to the request. Cloud dictation leaves live previews, hands-free conversations
and spoken approvals on the local recognizer. Keep Whisper installed for these and
for fallback if the service fails or takes more than eight seconds. The result still
goes into your editable draft. A custom `command` recognizer handles its own audio
separately and disables this option.

## What you hear and say

**Hands-free doesn't listen while twr reads a reply aloud,** nor for 0.8 s after it stops:
what the microphone hears then is twr's own voice, and it would come back as a message. The
dock shows Speaking, then "Listening again in a moment". To cut a reply short, click the
dock's row or its orb (both are **Quiet** while it speaks), click the reply's ■ (its ▶ while
it is read, [read-aloud.md](read-aloud.md#live-mode-and-on-demand-reading)), or press Space with the focus outside a field
or a control (it stops reading, and listening starts again a moment later), or **Stop
hands-free voice**. Away from the conversation (the grid, Settings), where there is no dock,
the header shows a **Quiet** button while this computer reads.
If you are already talking when a reply starts, the reply waits until what you said is sent,
then is read in full.

With headphones, where nothing comes back, you can talk over the voice instead:
`listen_while_speaking = true` in `[voice]` keeps hands-free listening while it reads, as push
to talk always does. Then start talking and the voice stops at once, without waiting for the
hub. The desktop dock turns it on for you: when the default output's name says headphones
(AirPods, a headset, "Headphones" and the like, from the browser's list of audio devices) it
offers **Let me talk over replies**, and once it is on it shows **Talk to interrupt**. That
is a guess from a name: a wired jack on some Linux systems, or an output the browser doesn't
name before the microphone is allowed, reads as speakers, and nothing is offered. **Listen
while speaking** in the dock's Voice settings and in Settings › Voice › Hands-free sets it
either way. On a phone, hands-free always stops listening while it speaks.

**With a screen reader,** hands-free doesn't turn live reading on, so twr's voice doesn't
talk over the screen reader's; replies still show, and the read-aloud control turns reading on
if you want both. If an earlier hands-free session turned live reading on and a screen reader
runs now, hands-free turns it off again (only what hands-free turned on: a choice made with
the read-aloud control stays). The desktop app knows a screen reader is running from Electron
(`app.isAccessibilitySupportEnabled()`, which VoiceOver, NVDA, JAWS and Orca turn on, and some
other assistive tools too, such as a few window managers and automation tools). The phone
apps can't tell: their web view exposes no such signal to the page, so on a phone live
reading turns on with hands-free as before, and `/read off` turns it off. In hands-free conversation, what you said is recognized, and then:

- **A message.** It goes to the orchestrator, marked as spoken. The message that was being read
  is skipped, and the queue goes on.
- **One of voice mode's own words, said alone.** These control the audio and are never sent:

  | Say | Does |
  |---|---|
  | "stop", "quiet", "be quiet" | stop reading and empty the queue |
  | "pause", "keep reading", "continue" | pause; go on |
  | "skip", "next" | the next message |
  | "repeat", "say that again" | read the last message again |
  | "never mind", "cancel" | drop what is waiting for confirmation |
  | "stop listening", "voice off" | end the hands-free session |
  | "catch me up", "brief me" | a [briefing](#briefings): a line per worker |
  | "what needs me" | a briefing of only what waits for you |

  "Stop the api worker" is a message: only the word alone is a control. They work whenever
  hands-free conversation is listening; while hands-free waits for a reply to end, use the **Quiet** button.
- **Nothing,** or twr's own voice heard back through the speakers: dropped, and the reading
  goes on. A transcript counts as an echo when most of its words, in order, are words of a
  message read aloud a moment ago.

Hands-free messages always go to the orchestrator, whichever thread the message box is aimed
at, without changing its draft. Dictation stays in the current message box and follows its
destination when explicitly sent. Dictation treats words such as "stop" and "cancel" as
literal text; the spoken audio controls above apply only in hands-free conversation.
Dictation does not turn on reply playback; an existing reply paused during dictation resumes
when recognition finishes.

## Spoken messages never answer by themselves

A recognizer can mishear: "allow" for "a loud", "two" for "too". So a spoken message is never
applied as an orchestrator short command (an answer to a permission or a question, a mode change), whatever
it says. When one reads as one (`allow it`, `@api yes`, `set all to bypass`), the hub sends
nothing and hands it back. The app shows it: **Review in message box** puts the text in the
message box, where you send it as typed, or edit it; **Discard** drops it. Saying "never mind"
drops it too in hands-free mode. Dictated text keeps its spoken origin through edits and
encrypted draft saves/reloads: the first **Send** still uses the hub's spoken-message check.
If it requires review, **Review in message box** explicitly makes that draft typed; a separate
**Send** then submits it. Dictated slash/shell commands and **Run as loop**
also require this explicit review before they can run. A direct worker message is a prompt,
not an answer to the hub's waiting permission or question.

Hands-free messages send at once; dictation waits for **Send**. Neither unreviewed spoken
path uses the offline outbox or automatic retries. With the hub disconnected, capture is off
and dictated drafts remain editable, saved with their spoken origin, until reconnected.

### Confirming a spoken answer

A spoken message still never answers by itself. With spoken approvals turned on for the
device (off by default), one that is, as a whole, exactly one answer to exactly one open
request gets one more step instead of only being handed back: the hub reads the request back,
and only a second, exact phrase answers it.

- **Only a whole, plain answer.** The message must be one answer of the
  [short-command grammar](orchestrator.md#short-commands) to one request and nothing else:
  "allow web", "deny the api one", "yes @web", "no" or "allow it" with one request open, with
  one "please" at the end at most ("allow web, please"). Any other word, and there is no
  read-back, only the usual hand-back: "allow web after tests pass" or "allow web to run
  tests" says more than a yes, and the hub never confirms less than you said.
- **The read-back is the hub's, never the agent's.** It is built from words twr trusts: the
  answer, what the request does as twr reads it from the request's structured fields, and the
  worker's name ("web wants to run git push origin twr/web"). A question is only "web asks a
  question. To answer yes, say confirm yes, or never mind.": its text is never said. Nothing
  the agent wrote is said: not a tool's description, not a comment, not a question's text. A
  part an agent or the orchestrator could choose (an argument, a file name, a URL's host, the
  worker's name) is said only when no word in it is an answer word or "confirm", "say",
  "never", "mind" (a branch named `say-confirm-allow`, a worker renamed `confirm-allow`),
  however its words are joined (`sayConfirmAllow`, `allow2`; "confirm" anywhere in a word,
  `confirmallow`, `unconfirmed`), and no word is longer than 40 letters; otherwise the request
  is answered on screen.
- **What is read back is a short list.** A command is read back only when it is one plain
  command twr knows, said whole (at most 80 characters, never cut):

  | Program | Read back |
  |---|---|
  | `git` | `status`, `diff`, `log`, `show`, `fetch`, `push` (no option before the subcommand; for `push` and `fetch` no force, delete, mirror, prune or `--no-verify`, no `+ref` or `src:dst` refspec, not even inside combined flags like `-uf`) |
  | `cargo` | `test`, `build`, `check`, `clippy`, `fmt` (no `--config`, `-Z`, `--manifest-path`, `--fix`) |
  | `npm`, `pnpm`, `yarn` | `test`, `run` with a `test`, `build`, `lint`, `check`, `typecheck`, `tsc`, `format` or `fmt` script (`test:unit`, `build-web`) |
  | `go` | `test`, `build`, `vet` |
  | `ls`, `pwd` | |

  Each flag must be one twr lists for that command, and each argument a plain word (letters,
  digits and `._/:@=+~^-`, no `..` part, not absolute, no `~`). A flag that takes a value
  (`-p api`, `-D warnings`, `-run TestX`, `git log -n 5`) takes the next word, a plain word
  too, and never counts as an argument or the script: npm names a workspace only as
  `--workspace=web` (`npm run -w test deploy` runs `deploy`, so it is answered on screen),
  pnpm and yarn none. No flag twr lists names a place: `--manifest-path`, `--target-dir`, `-C`
  or `-o` is answered on screen. A second command (`;`, `&&`,
  `|`, a newline), a redirect, a quote, a variable, a subshell, a glob, a comment, a
  `VAR=value` prefix or a wrapper (`env`, `command`, `nohup`, `sudo`, ...) never passes, so
  `rm` behind any of them is answered on screen. A file is read back relative to the worker's
  folder (its worktree): "web wants to edit src/app.rs". A file outside it (an absolute path
  elsewhere, `..`, `~`), a search of a folder outside it, a command run elsewhere, or a request
  the runtime itself flags as reaching outside what it may touch, is answered on screen. The
  hub also follows symlinks for a worker on its own computer: the deepest part of the path
  that exists, resolved, must be inside the folder, resolved too, so a link in the folder to
  one elsewhere (`out` → `/etc`), a file not made yet under such a link, or a link that leads
  nowhere is outside. A worker on another box, or a folder the hub can't find, has no file
  read back. Where the hub can tell without knowing the folder (an absolute path's words and
  characters), the request shows its 🔒 at once. A URL
  is read back as its host and path (no user, query or fragment).
- **The confirmation is two words,** "confirm" and the answer: "confirm allow", "confirm
  deny", "confirm yes". Said exactly (any case, spaces between the words, and a `.` or `!` at
  the end at most: "confirm, allow" is not it), it answers the request as a tap on that button
  would, as you, and the log records that it was spoken (`ext.twr.voice` on the
  `attention.resolved` event: what was heard, the phrase and the read-back). Anything else, and
  "never mind", answers nothing.
- **It is bound and short-lived.** The app asks the hub for a session when spoken approvals
  start (`voice.session`). The hub ties it to the app: its identity and the process on your
  machine that connected, so the app's own connections share it and no other program can use
  it, even one that calls itself the same name. It ends when the app's last connection to the
  hub closes, or when the app ends it (`voice.session_end`, as hands-free stops), with any
  confirmation waiting in it. A phone's connection goes through the phone gateway, whose
  connection to the hub stays up for a while after the phone goes: the gateway ends the
  phone's sessions as soon as the phone's connection closes, and a confirmation that reaches
  it after that answers nothing. A confirmation belongs to that session and to
  the request as it was read back: if the request is answered on screen, withdrawn or raised
  again meanwhile, or the worker was created or renamed after you last looked, nothing is
  answered. It can be used once; any failure, or "never mind", uses it up. Its window starts
  when the app has said the read-back, not before, so a long read-back doesn't eat the time to
  answer: once the app finished saying it and the 0.8 s it doesn't listen after speaking (its
  own voice) passed, it tells the hub it listens (`voice.listen`, once per confirmation), and
  the hub takes the confirmation for 15 s from then. The app listens for 10 s of those, counted
  from just before it told the hub, and stops a second before the hub's 15 s run out, so a
  confirmation it sends in time reaches the hub in time. A confirmation sent before
  `voice.listen` answers nothing, and one nobody listens for within 60 s of the read-back
  being handed out is gone.
- **Some requests are answered on screen only.** No read-back is offered for anything not
  read back above, and in particular for: deleting or overwriting something (`rm`, `git push
  --force`, `git reset --hard`, a thread's deletion), changing a permission mode or the sandbox
  (plan mode, bypass), a request with settings beyond its command (extra sandbox or network
  grants), one outside the worker's folder, one twr can't describe exactly (an MCP tool, a
  patch, a request without its structured fields), one whose answers can't be said safely
  (a question with several parts, any option that isn't an answer word, two options of the same
  kind), the orchestrator's proposals and twr's own cards. The hub says why
  (`screen_only_reason`, also on the request itself when it can tell without knowing the
  worker's folder), and the app says "look at the screen".
- **Only you confirm.** The orchestrator can neither open a session, confirm nor cancel a
  spoken approval: its connection is refused those calls (`unauthorized`), and its MCP server
  has no tool for them.

**What a spoken approval vouches for.** A spoken approval is the same as tapping that answer
on the same request card, and no more: the read-back carries exactly what the card shows of
the request (the program, its listed flags and arguments, the file, the host), so "confirm
allow" vouches that you heard that and agree to it, as a tap vouches that you read it. It does
not vouch for what that command then does. A repository-defined command (`npm test`,
`npm run build`, `cargo test`, `go test ./...`, a lint) runs whatever the repository's
scripts, build files and tests say, which the worker may have just written; that is as true
of a tap on Allow as of a spoken one, and twr reads such commands back on purpose (they are
most of what a worker asks for). What spoken approvals add on top of a tap is only what
hearing can get wrong: a request that can't be said exactly, or whose words could pass for
the answer, stays on the screen.

When the hub refuses a confirmation, it says why in a sentence the app can read out: "That
took too long, so nothing was answered; look at the screen.", "I didn't hear confirm allow,
so nothing was answered; look at the screen.", "That request changed; look at the screen."
The protocol is in [SKILL.md](../SKILL.md) (`say`, `voice.session`, `voice.listen`,
`voice.confirm`, `voice.cancel`, `voice.session_end`).

#### In the apps

**Spoken approvals** is a setting of each device, in Settings › Voice and in the dock's Voice
settings, off until you turn it on. With it on, hands-free asks the hub for a session as it
starts, again after a reconnect, on another hub or workspace and when the hub says it lost
it, and ends it (`voice.session_end`) when hands-free stops; with it off, no session is asked
for and no message asks for a read-back.

The app fails closed: only something you said that it knows began inside the window, after a
read-back it said to its end with nothing else playing, reaches the hub as a confirmation.
Anything else answers nothing.

- **The read-back is said on this device,** with its voice (the read-aloud voice chosen for
  the language on a computer, the platform's on a phone), whether live reading is on or off.
  Hands-free doesn't listen while it is said, nor for 0.8 s after, even with Listen while
  speaking on (the read-back says the confirmation phrase itself). The 10 s start only then,
  with a short two-note chime (no words) as the read-back ends.
- **This device's speaker waits for the whole approval,** from the read-back to the answer
  (or its cancelling), whether it was reading something or not: a reply being read pauses and
  goes on after, and a reply or announcement that arrives meanwhile waits. On a computer
  whose replies another speaker reads (the TUI's `twr speak`), that one is paused through the
  hub; if it can't be, the confirmation is cancelled, since the app can't hear when that
  speaker plays. A phone also keeps every utterance the gateway sends it waiting while it
  says its own words and while a confirmation waits, and plays them after. A speaker you had
  paused stays paused.
- **The read-back must be said to its end, alone.** If it can't be said (no voice on this
  device, the voice failed, voice ended on the phone under it), is quieted, is cut short
  (another app takes the audio, the phone's speaker stops) or something else of twr's is said
  over it, no window opens: the confirmation is cancelled at the hub, and the screen says "The
  request wasn't read back in full, so nothing was answered; look at the screen." If this
  device's speaker starts reading during the read-back anyway (a reply asked for elsewhere),
  it is cancelled the same way ("Something else was read aloud over the request, …"). Nothing
  more is said. Once the window is open, a speaker that starts keeps hands-free deaf while it
  plays: the dock says "Not listening while something plays", and the window runs on.
- **Only what began inside the window counts.** The recognizer names each utterance as it
  begins and as it is recognized, and going deaf drops everything under way, recognized or
  not: what you (or the speakers) said before or during the read-back never comes back after
  it as a confirmation, however long it takes to recognize. A transcript whose start the app
  can't tie to it counts for nothing. The phone apps' recognizers (iOS Speech, Android's
  SpeechRecognizer) name their utterances too and drop what they were recognizing as the
  read-back starts; words a phone's recognizer gives with no start (some Android services
  skip it) are taken as a message, never as a confirmation. A recognizer that doesn't name its
  utterances has spoken approvals off (Settings and the dock's Voice settings say why), and
  its requests are answered on screen. A transcript said while this device's own voice spoke, that reads as
  the read-back heard back, is dropped; one said while another speaker of this computer reads
  replies is not (the read-back is not that speaker's, and that speaker is paused for the
  approval).
- **One word heard over a speaker starts nothing.** A spoken answer heard while this device's
  speaker played, or while another speaker of this computer runs (the app can't hear whether
  it plays), is checked against what was read aloud lately, which takes two words at least:
  a lone "allow" could be that speaker's voice. Such a one-word answer gets no read-back (the
  hub's confirmation is cancelled at once), and the screen asks for the worker's name with it
  ("allow web") or the request's buttons.
- **While it waits, only four things are heard:** the confirmation, "never mind" (or
  "cancel"), "stop" (Quiet) and "stop listening". Anything else goes to the hub as heard, and
  the hub answers only the exact phrase; nothing goes to the orchestrator. The 10 s are
  checked as each transcript arrives, not only by a timer.
- **The dock says Waiting for confirmation,** with "Listening for “confirm allow” or “never
  mind”" (or "Not listening while something plays" while hands-free is deaf), the seconds
  left as a bar and in words, and **Never mind**. The attention dock shows
  the request as **Confirm by voice**: what was heard, the read-back, the countdown, **Confirm
  allow** and **Never mind**, and "Answers request web·a7 @ rev 3 only"; for a question, its
  text too (the read-back never says it). The next request is one line under it ("Next · 2 of
  3"). On a phone the hands-free sheet shows the same card, with large buttons.
- **Nothing announced says the phrase.** A screen reader's voice is heard like yours, so what
  the dock and the sheet announce while a confirmation waits is "Waiting for your
  confirmation" (or "Reading the request back"), never the read-back or "confirm allow"; the
  phrase stays on screen, out of every live region, the Confirm button's name for a screen
  reader is "Allow by tap", and the card gives a screen reader the read-back with "the
  confirmation phrase on screen" in place of the phrase. On a computer, while a screen reader
  runs, spoken approvals are off (requests are answered with their buttons; the setting says
  why). A phone can't tell that one runs: there only the announcements keep the phrase out.
- **Confirm is a tap, not a spoken answer.** It answers the request as its own button would,
  under every request card's rules: once on screen for 600 ms, from a press begun then, with
  nothing over it, and only at the revision read back (once the request changed it answers
  nothing). The waiting confirmation is cancelled at the hub first, so no transcript can
  answer it too, and the log records a tap, not a spoken answer. If the hub doesn't say it
  cancelled it (an error, or it had already gone), or the confirmation ended meanwhile (you
  left, the request changed), the tap answers nothing and says so; use the request's own card.
  A failure to answer is shown as an error, even once the card is gone.
- **Never mind** (said or tapped), the window running out, leaving hands-free, hands-free
  failing (a recognition error, an interruption, twr leaving the screen, voice ended on the
  phone), another page, workspace or hub, losing the connection, a briefing asked for, and the
  request answered or changed elsewhere all cancel it at the hub (`voice.cancel`), with a
  sentence on screen ("Nothing was answered.") and, for Never mind, the window running out and
  the request changing, said. A read-back still being said stops with it. What the hub says
  back, an answer or a refusal, is said as it is, once; nothing is tried again.
- **Screen only.** A request the hub keeps to the screen shows a 🔒 **Screen only** badge
  (the hub's reason as its tooltip) on its card, in the attention dock, the hands-free sheet
  and the dock's "Next" line; saying an answer to it says "That one needs the screen: …".

Without spoken approvals, answer a request by voice by asking the orchestrator in your own
words ("let the api worker run the migration"): the orchestrator relays it under the usual
rules ([orchestrator.md](orchestrator.md)), or use the request's buttons.

## Briefings

"Catch me up" and "what needs me" are answered by the hub itself, from the workers' state,
without a model and without writing to the orchestrator (`briefing` in
[SKILL.md](../SKILL.md)). Each worker gets one short line, in this order: waiting for you
("web wants to run git push origin twr/web."), working (a loop counts while it runs, between
its steps too), failed, finished (its latest turn completed, since a time the app gives, or
whenever without one), then the idle ones folded into one "+4 idle" line. The summary is one
sentence: "web needs you, 2 working, auth failed, 1 finished, 4 idle." "What needs me" says
only the waiting ones: "Only auth needs you right now.", "Nothing needs you.", or "3 need you:
api, auth and web." The read-back rules apply: a waiting worker's line names its request only
as a read-back would ("web needs your permission." otherwise), and a worker's name only when
it is plain ("a worker" otherwise); a finished worker's line adds the first sentence of its
report of that turn, unless it could pass for an answer: it has two words or fewer ("Yes.",
"Allow it."), a letter outside plain Latin, or a word of the answers twr hears, "confirm",
"say", "never" or "mind", however it is written (`confírm`, `con-firm`, `c.o.n.f.i.r.m`,
full-width letters, "con firm"). Each line also comes without the report's sentence, in the
hub's words only (`spoken`): with spoken approvals on, that is what the app reads aloud, so
what an agent wrote, in whatever words, is shown but never said.

Ask for one with the voice dock's **Catch me up** and **What needs me**, the phone's **Catch me
up**, **Catch Me Up** in the menu bar or tray menu (which brings the window forward), the
notification's **Brief me**, the command palette (Voice › Catch me up, What needs me), or by
saying "catch me up", "brief me" or "what needs me" alone in hands-free. The words are never
sent to the orchestrator. A Catch me up says what finished since the last one in that
workspace. One asked before twr is connected (the tray's Catch Me Up as twr starts, a
notification's Brief me that opens another workspace) waits for the connection to that
workspace, up to 20 s; one whose answer comes after you switched workspace or hub is not
read. A spoken approval waiting is cancelled first: a briefing never talks over a read-back
or through the time to confirm.

The briefing shows in the orchestrator's conversation as a block of its own, kept for this
session only (never written to the hub), newest at the bottom: the summary, then a row per
worker with its state as an icon and a word (Needs you, Working, Failed, Finished, Idle).
It belongs to the conversation it was asked in: when a new orchestrator conversation starts
(`/clear`, `twr orchestrator reset`, or a switch with `twr orchestrator use`, from this app or
any other client), the earlier briefings are cleared from it, one being read stops, and one
whose answer comes after is neither shown nor read. Another workspace or hub ends nothing:
its briefings are there again when you go back.
A row opens that worker's drawer. It is read aloud on this device even with live reading off:
the summary, then each line, the row being read marked (and announced as current); **Skip**,
**Repeat** and **Quiet**, as buttons on the block or said ("skip", "repeat", "stop"), act on
it. A device that can't speak only shows it. On a phone, the Talk row becomes a small voice
bar while it reads: the line said, **Quiet** and **Skip ›** (and "Say skip, repeat or stop"
only while hands-free hears them, else "Tap Quiet or Skip").

With spoken approvals on, a briefing (and its **Repeat**) says only the hub's own words: each
line's `spoken`, never a worker's report, which stays on the block. Hands-free doesn't hear it
then, even with Listen while speaking on, so "skip", "repeat" and "stop" are its buttons.

## Setting up recognition

### Reusing browser capture

The shared client module `clients/shared/voice.ts` exports `createWebCapture` independently
of the composer. Its `VoiceCapture.start` accepts `push`, `hands-free`, and `one-shot`.
Call `status()` first to load the configured silence interval, then start the chosen mode
with transcript/error callbacks and any expected-word hints.

`one-shot` starts one utterance and ends automatically after speech followed by the
configured silence. It releases microphone tracks and audio resources before transcription
delivers its final result. It does not require another click to send and does not resume
listening after that utterance. Initial silence waits for speech or explicit cancellation;
a client needing an initial-silence timeout must supply one. This mode is available through
the browser capture API; the existing composer controls retain their push/hands-free
behavior, and native/mobile recognizers reject unsupported one-shot requests explicitly.

`cancel()` drops the current recording and suppresses stale transcription callbacks. It
cannot abort a transcription promise supplied by the caller; the host recognizer is
responsible for its own timeout and process cleanup. A replacement capture has independent
microphone resources and callback state. One-shot capture is voice-activity detection, not
wake-word detection.

`start(mode, events, hint, options?)` takes, for that capture only:

- `endSilenceMs`: the silence that ends an utterance, instead of `[voice] pause_ms`, kept
  within 500-10000 ms. Push ends at `stop`.
- `manualHints` replaces the regular hints for local push and one-shot recordings. In
  **Settings → Voice → Local recognition** you can add ten spellings on this device.
  The preview lists accepted spellings, including Latin-1 accents, and counts skipped entries.
  The desktop app prioritizes the selected thread and related project or repository labels
  over other threads. The 24-word limit includes aliases, repository basenames and developer
  vocabulary. These hints guide recognition without rewriting the transcript.
- `quickTurns` controls **Adapt pauses to what I say** for local hands-free capture.
  A few complete English or Spanish questions can finish after 1.5 seconds of sustained
  quiet. If a draft ends in an unfinished phrase like “do not” or “hasta que”, the detector
  waits for the longer of 3.2 seconds and the configured pause. Resuming speech resets
  that decision. While waiting for a draft, the detector uses the longer pause. A conflicting
  earlier draft prevents early completion. A failed draft restores the configured pause. The switch
  defaults to off and has no effect with spoken approvals enabled. Push-to-talk still
  ends on release.
  A recording that hits the time limit before finishing (30 seconds automatic, two minutes
  push-to-talk) stops with an error and sends nothing from that turn.
- `speculate`: see below. By default only with a local recognizer (the last `status()`
  says `local: true`): with `[voice] engine = "command"`, which may send the audio to a
  hosted service, the audio of an utterance you then cancel or talk on through would
  already have been sent. `true` asks for it anyway, `false` never.

The end of each utterance is cut to 300 ms of silence after the last speech (the pre-roll
before it is kept), so the recognizer works on the speech, not on the pause that ended it.

**Live drafts.** Local push and one-shot capture request a display-only transcript after
950 ms of audio and update at most once per 900 ms. This is rolling recognition of the
last 12 seconds, with an ellipsis once the window slides. The final uses the full recording.
There is one pending preview at most. Slow previews reduce the update rate and a preview
over one second disables further periodic drafts for this recording. Cancellation and
release discard late updates. Set `speculate: false` to disable drafts and pause recognition.

**Shared corrections.** Under **Settings → Voice → Local recognition**, enter a spelling
and click **Remember spelling**. Click an existing entry to remove it. TWR and Dilo share
up to ten explicitly saved spellings in `~/.config/twr/speech-spellings.json` under the
same OS account. The desktop host prepends these to the local manual hints and removes
duplicates. Avoid secrets. The list never rewrites recognized text. It is independent
of the per-app glossary, the hub, ambient audio, spoken approvals and remote recognition.

**Optional second pass.** Once local voice is working, choose **Install Small and Turbo**
(up to 1.06 GB), then enable **Check manual dictation with Small and Turbo**. A matching
`twr voice serve` with the `adaptive` feature is required. Push dictation uses automatic
language detection even when the configured language is fixed. Hands-free keeps its
configured recognizer. Both models can remain loaded for five minutes after use.

Small runs first. Spanish words or accents, a lack of English cues and some signs of
recognition trouble trigger a Turbo pass. These are text heuristics. The server selects
one full answer, or returns an empty answer with `via=withheld` if the models disagree
on checks such as negation, digits, known assistant names or a large length difference.
These checks are incomplete. Review dictated text before sending. An error or disagreement
in adaptive mode never falls back to another engine or retries the same paused recording.

**Speculative recognition.** In hands-free and one-shot captures, once 600 ms of silence
follow speech, the utterance so far is recognized right away, through the capture's own
queue (so recognitions never overlap, and come out in order). If the utterance then ends
with no speech since, that result is its `final`, without recognizing it again: the audio is
the same, since the pause is cut to 300 ms either way. If the user goes on talking, the
speculative result is discarded as a final and the whole utterance is recognized when
it ends. There is at most one per pause, none for pauses shorter than 800 ms, none in
push to talk, and by default none unless the recognizer is local. With a recognizer as fast as the pause, the transcript is ready when the
utterance ends.

`createWebCapture(transcribe, status)`'s `transcribe(wav, hint, { speculative })` says which
kind each call is. A host keeps showing "listening" or "hearing" while `speculative` is true
(the user may not be done) and "transcribing" otherwise. A host that can't take a
speculative call now (its recognizer is busy) rejects it: the utterance is then recognized
normally when it ends, and an error is reported only from that call. A resolved value is
taken as the transcript, an empty one included.

Speculation is on by default only while the last `status()` said the recognizer is local, and
`[voice]` can change during a capture (`twr` reads it again for each recording). A host that
must never send what the user has not finished saying to a recognizer elsewhere maps
`speculative: true` to `localOnly` (`DesktopVoice.transcribe(wav, hint, { localOnly: true })`,
desktop/voice.ts): `twr` then checks the recognizer as it takes the recording, and with one
that is not local fails ("... not local ...") without running it. The capture takes that as a
declined speculation. For sessions started locally, the desktop host passes
`localOnly` on the final too. If the recognizer changed to a hosted command the final
fails without sending it audio. Sessions started with a command recognizer retain its
usual behavior and receive neither the private glossary nor periodic drafts.

### Desktop recognizer setup

On the desktop, twr recognizes speech with [whisper.cpp](https://github.com/ggml-org/whisper.cpp)
on your machine:

```sh
brew install whisper-cpp   # macOS; on Linux, whisper.cpp from your distribution or from source
twr voice setup            # downloads the model whisper.cpp recognizes with (148 MB, once)
twr voice status           # says `voice: whisper (on this machine)`, or what is still missing
```

`twr voice setup` puts whisper's `base.en` at `voice/ggml-base.en.bin` in twr's data directory,
the model an empty `[voice] model` means. It downloads it from whisper.cpp's own models on
Hugging Face over HTTPS, from one commit of that repository built into twr (not whatever the
`main` branch holds now), and keeps it only once it is whole and its SHA-256 is the one built
into twr too. Existing files are fully verified before being reused; a file at that path that
fails verification (another build of the model included) is replaced by a verified download,
so keep a model of your own elsewhere and name it with `[voice] model`. Downloads use private,
unique temporary files and replace the destination atomically only after verification;
interrupted or invalid downloads leave an existing model intact. In the desktop app, turning voice on
before the model is there offers **Download model**, which does the same. `base.en` recognizes a
short message in well under a second on Apple silicon once loaded (the first one after a start
takes a few seconds).

For English and Spanish, download the multilingual model explicitly:

```sh
twr voice setup --model base
```

This provisions `voice/ggml-base.bin` in twr's data directory. Set `[voice] model` to its
absolute path and `language = "auto"` to detect the language of each recording, or choose
`"en"` or `"es"`. With `TWR_HOME=/absolute/home`, the model is at
`/absolute/home/data/voice/ggml-base.bin`. `--model base.en` explicitly provisions the English
model. Every choice uses pinned size and SHA-256 metadata; setup does not edit configuration.
Setup without flags keeps its English default and refuses a nonempty configured model path.

For fewer wrong words, download whisper's `small` models (488 MB each): `--model small`
(multilingual, `voice/ggml-small.bin`) or `--model small.en` (English, `voice/ggml-small.en.bin`),
then name it in `[voice] model`. They recognize clearly better than `base`, and tell the
language of a short recording apart more reliably with `language = "auto"`, at about three
times the size and twice the time (a two-second message takes about 0.4 s instead of 0.2 s on
an Apple M6). A recording's language is always surer when `language` names it (`"es"`) than
with `"auto"`.

To try multilingual quantized Large v3 Turbo (574 MB), run
`twr voice setup --model large-v3-turbo-q5_0` and set `[voice] model` to the absolute path
of `voice/ggml-large-v3-turbo-q5_0.bin` in the data directory. Use `language = "auto"`
for multilingual commands. Restore the previous path and language to switch back. Setup
checks the pinned size and digest and leaves your configuration unchanged.

Naming the language can also be faster, on slow machines most of all. With `"auto"`, whisper runs
its encoder twice: once to guess the language, once to recognize. And with a language named,
twr shows whisper only the recording and five seconds after it (`-ac`) instead of its whole
30-second window. Together, a five-second command took about 1.7 s on four CPU threads with
`"auto"`, 0.95 s with `"en"` alone, and 0.35 s with both; on 14 spoken commands in English
and Spanish the words were the same. With `"auto"` the window stays whole, since a shorter
one made whisper mishear how commands begin. (It was three seconds after the recording while
recordings ended with the whole pause; with the pause cut to 0.3 s, three seconds made
whisper repeat and make up words in Spanish, and five seconds cost no time.)

For comparisons on Metal, start the app or `twr voice serve --stdio` with
`TWR_VOICE_WARM_FIXED=1`. This keeps a full, fixed recognition window on the server even
for a named language. Unset it to restore the default fitted CLI window for named
languages. `--no-server` takes precedence. Check accuracy and speed on your machine.

`twr voice status --json` includes `setup_model` when a missing canonical model can be
provisioned with `setup --model <name>`. Its existing `setup` flag still means setup without
flags can help. Status checks availability and file presence; setup verifies model integrity.

The names of your threads are passed to the recognizer as words to expect, so
"api" is heard as `api`.

`[voice]` in the config of the machine with the microphone (the hub reads none of it):

```toml
[voice]
engine = "auto"        # auto | whisper | command
whisper = ""           # whisper.cpp's CLI; empty: whisper-cli (or whisper-cpp) on PATH
model = ""             # empty: voice/ggml-base.en.bin in twr's data directory
language = "en"        # as whisper names it (en, es, de...), or "auto"
command = []           # engine = "command": a program and its arguments, run without a shell
timeout_secs = 60
pause_ms = 2000        # hands-free: the silence that ends a message (500-10000)
listen_while_speaking = false  # hands-free listens while replies are read (headphones)
```

`pause_ms` and `listen_while_speaking` are read by the desktop app each time voice mode turns
on. A shorter pause sends sooner and cuts more sentences short; a longer one waits longer
after you finish. Phones read no `[voice]`: they always pause for 2 s and stop listening
while replies are read.

`engine = "command"` runs your program instead, with no shell: the recording on its stdin (a
16 kHz mono 16-bit WAV, at most two minutes), the text on its stdout, the expected words in
`TWR_VOICE_HINT`. For a hosted recognizer:

```sh
#!/bin/sh
# ~/.local/bin/stt-openai: twr voice's command engine with OpenAI's transcription API.
exec curl -sS https://api.openai.com/v1/audio/transcriptions \
  -H "Authorization: Bearer $OPENAI_API_KEY" \
  -F model=gpt-4o-mini-transcribe -F response_format=text -F file=@-\;filename=speech.wav
```

With a command engine the audio goes wherever your program sends it, and the app says so while
it listens ("audio leaves this device").

`twr voice transcribe < speech.wav` prints the text of one recording, for testing a setup or
for scripts (`--json` for `{"text": ...}`, `--expect "api docs"` for words to expect).
`--local-only` recognizes it only with a recognizer of this machine (whisper): with
`engine = "command"` it exits non-zero, saying the recognizer is "not local", and runs
nothing.

### A recognizer kept warm

`twr voice transcribe` runs whisper.cpp's CLI for each recording, which loads the model
each time: most of what a short command costs on a fast machine. `twr voice serve --stdio`
answers the same requests from one long-lived process, and the desktop apps use it when
their `twr` has it (an older one: `transcribe`, as before). For the whisper engine with
`language = "auto"` it runs whisper.cpp's own `whisper-server`, which keeps the model loaded.
The server comes from the same packages as `whisper-cli` and is looked for beside it
(Homebrew's `whisper-cpp` and Arch's `whisper-cpp` ship both). Its answers are those of
`transcribe`, with the same config: the recording's checks, silence answered without a
recognizer, the expected words as whisper's prompt, the language, whisper's whole window,
the text cleaned the same way, and `timeout_secs`. The server gets the CLI's own decoding
settings (beam search of 5, no timestamps). On 40 commands in English and Spanish its text
was the CLI's, word for word. `[voice]` is read again for each request: a new model or CLI
stops the server, and a new one starts for it.

With a language named (`"en"`, `"es"`), each recording still goes to the CLI, which fits
whisper's window to it. whisper-server takes a window per request, but in whisper.cpp 1.9.5
what it recognizes then depends on the windows of the requests before (the same recording
came out differently after a longer one), and the whole window instead would be slower than
the fitted CLI on CPU threads.

It falls back to the CLI, for that recording, whenever the server is not ready yet (the
first recording right after a start), missing, or failing (a server that failed is stopped
and started again a little later, at most three times in a row). The server recognizes one
recording at a time, and a recording's time starts when its turn comes (a speculative
recognition before it is not charged to it). It is then given three seconds (a quarter of a
second more per second of audio), or three times what recognizing took here lately (its own
answers, the CLI's runs for that model), whichever is longer, while the CLI keeps twice its
own time (half of `timeout_secs` until it ran). A server that does not answer in that time is
stopped and the CLI recognizes the recording. What the CLI then takes tells slow from hung:
a server that had twice the CLI's time is hung, and that counts as a failure; one that had
less was only slow (a larger model, or no GPU), and is started again and given more from then
on. The time is shared so only when it can cover both: the server's share what recognizing
is expected to take here (its three seconds until anything was learned), the CLI's more than
the CLI took. Otherwise (a short `timeout_secs`, a slow model) the CLI has the whole time, as
`transcribe` would, rather than both running out of it; and a CLI that ran out of its share
after the server did is noted as taking at least that (the server too), so the next
recording is not split the same way. With `small` on two CPU threads (`-ng -t 2`, 5.7 s a command), the first recording after
the start went to the CLI after 3.8 s, and every one after it to the server; two at once
(speculative, then final) both did, the second in 11.4 s. So the server is never slower than
`transcribe` but for that once. On an Apple M6 with `base` and `"auto"`, a command of two to five seconds took
a median 78 ms instead of 207 ms with Metal, and 1.09 s instead of 1.30 s on CPU threads
(`-ng`, as on a Linux machine without a GPU). The `command` engine runs your program for each
recording, unchanged.

The protocol is one JSON object per line. The first line out is
`{"type":"ready","protocol":1,"features":["local_only"]}` (an older `twr` names no `features`,
and ignores `local_only`).

```text
> {"id":1,"op":"transcribe","wav":"<the WAV, base64>","hint":["api","docs"]}
< {"id":1,"text":"Check the api thread.","via":"whisper-server"}
> {"id":2,"op":"warm"}
< {"id":2,"warm":true}
< {"id":3,"error":"the recording is not a WAV file"}
```

`hint` is the words of `--expect` (an array, or one string). With `"local_only":true` the
recording is recognized only if the recognizer `[voice]` names as the request is taken is
local, as with `--local-only`; else the answer is `{"id":1,"error":"... not local ..."}` and
nothing was run. `via` says what recognized it
(`whisper-server`, `whisper-cli`, `command`, or `silence`). `error` is what `transcribe`
would print. `warm` starts the server now (an app calls it when it starts listening) and
answers once it is ready, or `{"warm":false,"reason":...}` when there is none. Answers carry
their request's `id` and may come out of order. Four requests are answered at once at most,
and only a few answers wait for stdout to be read: past that the next request waits in stdin,
so a program that writes requests without reading the answers is held up rather than `twr`
holding them all. The end of stdin stops it once what was asked is answered; SIGTERM stops it
at once, with stdin still open, and so does its stdout closing (the reader of the answers gone,
noticed within a fifth of a second even with nothing to write). An app that gives up on a request (it did not answer in time)
closes its stdin and sends SIGTERM, and uses a new `twr voice serve` (or `transcribe`) for
the next recording, not that one. `--no-server` (or `TWR_VOICE_NO_SERVER=1`) never starts a
server: each recording goes to the CLI.

The server starts on first use, is stopped after five minutes without a recording, and
stops with `twr voice serve` however it ends: it runs under a small watchdog (`sh`, with
fixed arguments) that stops it when the pipe to `twr` closes, even if `twr` was killed. A
server that ignores SIGTERM is killed two seconds later (the watchdog outlives it, so its
process group is still there to kill). `twr` signals that group only while the watchdog, its
child, is not reaped yet, and reaps it only where it signals (one owner, one lock): it sees the
watchdog exit without reaping it, so a signal can't reach a group whose id was freed and taken
by another process. So that the system never reaps the watchdog in its place, `twr voice serve`
sets SIGCHLD back to its default as it starts when it inherited it ignored, and checks the
watchdog is still its own unreaped child before each signal. The watchdog itself, once the pipe
closes, signals only its own process group (never the server's pid, which it may have reaped).
While it runs, the model stays in memory (148 MB for `base`, 488 MB for `small`).

It listens only on 127.0.0.1, on a free port, and answers only under a random 128-bit path
(`--request-path`): a web page in a browser can't reach it (whisper-server's replies allow
any origin, so without the secret any page could have it transcribe), and neither can a
local program that doesn't know the secret. Requests reach it in memory, and no recording is
written to disk. It serves one file: a random proof under a random name, in a directory only
you can read (its `--public` directory). The port is found free and released for the server
to bind, so another program could take it first; nothing is sent under the secret, and no
recording, until what answers there has served that proof, which only a process running as
you can read (asked again before each recording), and then only on the same connection, kept
open, that served it: whoever holds the port later can't answer there, and a server that
closes it after the proof gets nothing (the CLI recognizes). Another user's program on the port gets
that request only, and recognition goes to the CLI. What remains: the secret is on
whisper-server's command line, which other local users can read in the process list (`ps`),
as can your own programs. One that reads it can have the server transcribe audio of its
own, or load another model file it can name (`/load`), which would change what your next
recordings are heard as until the server stops (five idle minutes, or the app quits). Another
user's program can't get what you said, which goes over connections of its own, only to the
proven server; a program running as you is not kept out (it could read the proof). On a
machine shared with people you don't trust, don't use the warm server: set `[voice] engine =
"command"`, or start the app with `TWR_VOICE_NO_SERVER=1` in its environment (the same as
`twr voice serve --no-server`).

## Where it plays

The desktop app starts a speaker of its own when you start hands-free conversation: `twr speak --control stdio
--announce --name "<computer> desktop"` for this machine's hubs, with live reading turned on for
the workspace. `--announce` makes it also say when something needs you ("api needs your
permission"), as `"attention"` in `[speech] read` does
([read-aloud.md](read-aloud.md#hearing-when-something-needs-you)): a fixed sentence with the
thread's name, never what the request says. Answer it on screen, or ask the orchestrator. It is an ordinary speaker ([read-aloud.md](read-aloud.md#speakers)): `/read status`
lists it, and it stops when the app quits. If the TUI's own speaker already speaks for this
machine, the app's waits, and voice mode pauses and resumes the one that speaks through the hub:
speakers of one machine share a device id, which `twr speak --control stdio` prints first
(`{"type": "speaker", "device", "name", "features"}`). Once a workspace's hub has registered
it, and again after each reconnect, it prints `{"type": "attached", "device", "workspace",
"attachment"}`, and `{"type": "detached", "workspace"}` once that workspace disconnects. The
desktop host publishes that as `attachedWorkspaces` on its speaker's state (the workspace added with each such line, removed when it disconnects, all cleared
while it stands by and once it ends; a workspace that disconnected stops counting toward
`playing`, `queued`, `following` and `reading` once what the speaker still says of it is over,
or at once with an older `twr`), `attached: true` while any workspace has it, and
`attachments` (workspace to that hub's id of this registration, kept and cleared the same
way), so an app can wait for its own hub's workspace (`speech.status`'s `workspace`) before
it speaks through that hub, and aim its requests at its own speaker's `attachment` rather
than at the device id the TUI's speaker shares ([read-aloud.md](read-aloud.md)).

The voice dock's read-aloud control (on the local desktop app) also attaches this speaker,
restoring the saved live setting without enabling the microphone. Hands-free uses the same
speaker and turns live reading on (not with a screen reader running: [above](#what-you-hear-and-say));
the control follows that change. Turning live reading off there leaves hands-free listening
under its usual rules. While the speaker reads, the dock shows the sentence being said, and
the conversation highlights it ([read-aloud.md](read-aloud.md#highlighting)): the speaker's
`reading` names the message (workspace, thread and event), which of its utterances, and that
utterance's words, which the app finds in the message it shows. A speaker without the words
(an older `twr`) gets the start of that message from the conversation instead. Never text
from a permission prompt.

When the desktop app shows a remote hub ([remote-clients.md](remote-clients.md)), the dock is
there too, and the work is split. The microphone, recognition (this computer's speech
model), read-backs of spoken approvals, briefings said aloud and the read-aloud voice stay on
this computer, as does **Listen while speaking** (`[voice] listen_while_speaking` in this
computer's config). What is said to a hub goes to the hub shown: messages, `voice.session`,
`voice.listen` and `voice.confirm`, `briefing`.

Replies are read aloud on this computer too, never on the hub's. This computer's own speaker
registers with this computer's hubs only, so for a remote hub the app asks that hub's gateway
to run a speaker for it, as a phone does ([mobile.md](mobile.md#voice)): the gateway attaches
it to the hub as "`<this computer>` desktop", sends each sentence to the app, and the app says
it with this computer's read-aloud voice and acknowledges it. Everything the app asks the hub
to read or control without naming a speaker names that one (its `attachment`, or its device
id from an older hub): a message's play button, `/read N`, `/read stop`, the dock's read-aloud
control, Quiet, pause, resume and skip, and hands-free turning live reading on. A request that
names a speaker (`/read 2 on <speaker>`, Settings › Speakers) still goes where it says. The
app's speaker starts with live reading as it was saved for it (off at first); the dock's
read-aloud control and hands-free turn it on as on this computer's hub. Its sentences and
twr's own words (read-backs, briefings) take turns on the one voice: twr's own come first, and
a sentence that arrives meanwhile waits. While one plays, hands-free doesn't listen (unless
**Listen while speaking** is on), as on this computer's hub. If the connection drops, the
sentence being said stops and the gateway goes on without it once the app is back. Leaving
the hub (for another, or this computer's) stops the app's speaker there, and leaving this
computer's hub for a remote one stops this computer's own speaker, so neither goes on reading
the hub left behind; coming back starts it again with live reading as it was.

`twr speak --control stdio` is how any program can drive a speaker: controls on stdin, one per
line (`pause`, `resume`, `stop`, `skip`, `quit`; anything else is ignored; `stop` also ends a
followed answer on the hub, which sends nothing more of it), and what it plays
on stdout, one JSON object per line when it changes: `{"type": "state", "workspace", "playing",
"paused", "queued", "live", "following", "error"}` (`playing` counts an announcement being said
too; `following`, a followed answer under way, also between its messages:
[read-aloud.md](read-aloud.md#speakers)), with `reading` while a message is said: its ids,
which utterance, and that utterance's words, the only text of the conversation written
there. The end of stdin quits it.

## Microphone and privacy

- **Only while voice is on.** The desktop app asks for the microphone the first time you turn
  voice on (macOS asks once, in System Settings > Privacy & Security > Microphone). Its window
  is granted the microphone only after you turned voice on, only for audio, and only for the
  app's own page. Push to talk records only while the button is down or until you click again;
  hands-free records until you stop it.
- **No recordings kept.** Each recording goes to the recognizer and is gone: whisper.cpp's CLI
  reads a private file (mode 0600, in a private temporary directory) that is removed when it
  is done, and the server kept warm takes it over a local connection, in memory.
  Nothing is written to the event log but the text you sent, as for a typed message.
- **The echo filter only listens to this device.** It compares what it hears with what the app
  read aloud lately; it never sends audio or text anywhere to do so.
- **On a phone, never without its page.** The phone's microphone opens only on screen, for
  the page that asked; it stays on in the background only for a hands-free session begun on
  screen with **Keep voice on in the background**, and the native side ends it at once when
  that page goes (a reload, its process ending), on a call, on Stop, or when the session ends;
  off screen it never opens again (an audio route change there ends voice). The
  lock screen, the notification and the Live Activity show a state and a count, never what
  was said or asked ([mobile.md](mobile.md#voice-in-the-background)).

## On a phone

A phone's thumb zone has one row, `[Catch me up] (Talk) [⌨ Type]`, with "Hold to talk · tap
for hands-free" under it ([mobile.md](mobile.md#one-screen)). The 72-point **Talk** button is
the dock's states too: a ring that follows your voice while it listens, a dashed ring while
it thinks, a filled disc while it speaks, an amber double ring while it confirms, each with
its word under it. **Hold** it (350 ms) to dictate and let go to transcribe into the message
box; **tap** it for hands-free. While the phone reads aloud a tap is **Quiet**. Hands-free
opens a full-screen sheet: a large orb with the state in words, one sentence in large type
(what you say, as it is heard, or the sentence being read, also highlighted in the
conversation behind it), the request that waits as one large card with its buttons,
or the confirming card with its countdown, **Confirm allow** and **Never mind**, and ✕ (or
Esc, or Android's back) to leave hands-free; while it speaks a tap anywhere but a button is
Quiet. **Catch me up** asks for a [briefing](#briefings); **Dictate** keeps its place for a
keyboard or a screen reader. **⌨ Type** shows the message box with this dock in it: the
microphone beside Send, and after Upload ⌨̸ (back to the Talk row) and **Voice settings**,
which then also holds Hands-free, Catch me up and What needs me; the phone remembers which.

A tablet has the desktop's voice dock, as a phone has after ⌨ Type, its controls at least 44 points. Recognition is the platform's own (iOS's
Speech framework, Android's `SpeechRecognizer`), on the device where the platform supports it,
and the replies are said with the platform's voice. The phone can't run `twr speak`, so the
mobile gateway runs a speaker for it on the hub's machine and sends it each sentence to say;
pausing, skipping and stopping act on the phone at once. Voice works while the app is in the
foreground; with **Keep voice on in the background** (off by default) a hands-free session
started on screen, or a reply being read aloud, goes on with the screen locked, and the
headset's play/pause is Quiet while twr speaks or reads and hands-free off or on otherwise
(never on from the background, from a bare play, or just after twr fell silent). A call or
another app taking the audio, Stop (the notification's or a media control's) or the page that
owns the session going ends it natively at once, and nothing comes back by itself ([mobile.md](mobile.md#voice-in-the-background)). See [mobile.md](mobile.md#voice)
for permissions, which platforms recognize on the device, and Android's limits on hands-free
listening.

## Limits

- One device at a time. Two devices listening in one workspace each send what they hear.
- Echo cancellation is the system's, and on the desktop it can't remove twr's voice: the
  browser cancels only what it plays itself, and `twr speak` plays through the system. That is
  why hands-free stops listening while a reply is read. With `listen_while_speaking`, or when
  another speaker of this computer reads (the TUI's), so the app can't tell when it plays, a
  hands-free session may hear twr: its own voice is dropped when recognized as such, but
  headphones are the reliable way.
- The TUI has no microphone: voice mode is in the desktop and mobile apps.
- The desktop app on a remote hub reads replies aloud only through a gateway that runs a
  speaker for it (this release's, on the hub's computer): an older one has none, and the app
  then says to update twr there instead of reading anything, on this computer or the hub's.
  It reads with this computer's read-aloud voice, at that voice's own speed (`/read rate`
  doesn't change it), one sentence at a time with a moment between them (each is a `twr voices
  try`), and the voice chosen for it is this computer's, not one chosen on the hub's
  ([Where it plays](#where-it-plays)).
- Phones listen only in the foreground unless **Keep voice on in the background** is on, and
  then only for a hands-free session started on screen: locking the screen or switching apps
  ends any other session, and nothing starts listening in the background. Reading aloud goes
  on there only to the end of the reply being read; later replies wait until voice is
  started again on screen. Whether iOS keeps the app's page running there has not been
  checked on a phone ([mobile.md](mobile.md#voice-in-the-background)).
- A headset's button held is push to talk only on Android, and only where the headset sends
  the key's repeats; iOS gives apps no long press.
