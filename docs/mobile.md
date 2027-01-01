# Mobile clients

The iOS and Android apps reuse the desktop React interface, Rust presentation state and CLI command catalog. Capacitor provides the platform shell. The app is a client of a separately running hub; it never runs agents or the hub on the phone. A phone has [one screen](#one-screen), the conversation, with what needs you and a Talk button under the thumb; tablets, a phone on its side and unfolded foldables (800 points and wider) keep the desktop's sidebar and inspector. Native fold events preserve the current conversation, destination and drafts through display changes. Request buttons behave as on the desktop: a tap answers only once the request's options have been on screen for 600 ms, including after the app returns to the foreground ([desktop workflows](desktop.md#workflows-and-cli-coverage)).

Opening a terminal gives it the available work area on phones, tablets and unfolded foldables. Collapse it to return to the conversation without stopping the shell. A separating horizontal hinge keeps the terminal within its usable pane; controls and output also adapt when the keyboard reduces that space.

## One screen

A phone has no tab bar: the conversation is its only screen, and everything else opens over it.

- **The header** is the place, `<hub> · <workspace> ▾` as one pill (the hub's button, then the workspace menu), what waits on you as a badge (**Needs you**, its count, every workspace's and hub's), and **⋯**. The thread strip under it scrolls sideways: the orchestrator and each thread as a chip, `+N` for the rest. Every control is a 44-point target.
- **Needs you** is the [attention dock](desktop.md#threads-and-attention-dock) at the bottom, one request at a time with its buttons full width, and **Minimize** folds it to one line (how many wait, how many are new) when the conversation needs the room; its expanded view (every request as cards) opens from the badge, from **Show all requests** on the dock, from the ⋯ sheet's **Needs you** and from a notification.
- **A request comes first.** Its answers stay whole and at least 44 points tall at the card's foot, and only the request above them scrolls. While the keyboard is up, or in a short window such as a phone on its side, the thread strip and the [open requests](desktop.md#open-requests) go, and the message box keeps its text, **Send** and one line saying who the message goes to and how many files go with it; minimizing or answering the request brings the rest back.
- **Threads** are the thread strip (a chip opens the thread's peek, `+N` the ⋯ sheet), and the ⋯ sheet's **Thread grid** and thread cards.
- **⋯** opens the sidebar as a sheet from the bottom: the header menu's actions at its top (the conversation's actions, Thread details, New thread, Needs you, Search conversations, Thread grid, Open shell), then the workspaces and their threads, **Manage** and **Settings**. A tap outside it, a swipe of the page behind it or Android's back closes it.
- **A thread's peek** (the [thread drawer](desktop.md#the-thread-drawer)) is a modal sheet from the bottom, three quarters of the screen, over everything else (the page behind it answers nothing, and focus goes back to what opened it): its grab handle and header pull it down to close it, as do a tap on the dimmed conversation above it, ✕, Esc and Android's back. A notification's tap or Brief me closes it. Choose **Open full · Message** to open the thread’s conversation and focus its message box. This also works when Talk is the default. The **To** picker keeps each conversation’s draft separate.
- **The thumb zone** at the bottom: the attention card, then the Talk row, `[Catch me up] (Talk) [⌨ Type]`, with what voice is doing under it ([Voice](#voice)). **⌨ Type** shows the message box, the keyboard and the full voice dock instead; the dock's ⌨̸ goes back to the Talk row. The choice is the device's and is remembered; a draft, attached files or focus in it keep the message box on screen either way (above the Talk row, as it is read). A phone without voice shows the message box only.

**Android's back** steps back as Esc does: it closes the top dialog or sheet (hands-free's, the ⋯ sheet, the peek, a form), an open menu or Needs you, leaves a thread's conversation or another page for the orchestrator's conversation, and only then leaves the app.

A tablet (800 points and wider, as an iPad or an unfolded foldable), and a half-open foldable whose left pane holds the sidebar, keep the desktop's layout: the sidebar, the header's own Needs you and ⋯ menu, the inspector beside the conversation, and the voice dock in the message box (on every phone and tablet the message takes the box's full width, with Upload, the voice tools, push to talk and Send on the row under it).

## Local development

From the repository root:

```sh
cargo build -p twr-cli -p twr-app
npm --prefix clients ci
npm --prefix clients run mobile:build
```

Android requires Java 21 and the SDK versions in `clients/mobile/android/variables.gradle`. Set `ANDROID_HOME` or create the ignored `clients/mobile/android/local.properties`. Then run `npm --prefix clients run mobile:android`. The debug APK is `clients/mobile/android/app/build/outputs/apk/debug/app-debug.apk`.

CI's Android job (`.github/workflows/mobile.yml`) keeps its debug APK as the run's `twr-android-build` artifact. It signs it with the key in the repository secret `ANDROID_DEBUG_KEYSTORE`, a base64 `debug.keystore` with Android's default password and alias (`android`, `androiddebugkey`), the same on every run (the job writes it to a file and names it in `TWR_ANDROID_DEBUG_KEYSTORE`, which `app/build.gradle` signs debug builds with; without that variable a debug build gets Gradle's `~/.android/debug.keystore`), so a phone installs each newer build over the last and keeps its hubs. The secret holds the maintainer's own `~/.android/debug.keystore`, so that Mac's local builds update CI's builds and the other way round. Android refuses an APK signed with another key over an installed one with "App not installed": uninstall the dev build first, which removes its data and pairing. A fork's pull request has no secret and gets a throwaway key. Each push to `dev` that builds the app also republishes its APK as the `android-dev` pre-release, so the latest dev build is always at <https://github.com/ignaval/twr/releases/download/android-dev/twr-dev.apk> ([install.md](install.md#android-app)). To set the secret from a keystore:

```sh
base64 -i ~/.android/debug.keystore | gh secret set ANDROID_DEBUG_KEYSTORE
```

For iOS, install Xcode 27.1 or newer, open it to accept its license and install an iOS Simulator runtime. Run `npm --prefix clients run mobile:ios`, or open `clients/mobile/ios/App/App.xcodeproj`. Simulator builds use local ad hoc signing and a Simulator-only Keychain identity; they need no Apple account or paid signing team. Device builds use the actual team’s provisioning identity. The deployment minimum is iOS 17.4, matching the explicit Safari build target. Android requires a system WebView based on Chromium 119 or newer; the native shell checks this before loading the UI. Building with the 27.1 SDK enables iPhone Duo reserved-region handling. The UIKit bridge observes native fold and camera regions; no experimental Safari flags are required.

Native QA prefers runtime 27.2 for phone/tablet and 27.1 for Duo. When that runtime is not installed (each Xcode installs only its own, such as 27.3), it uses the newest installed runtime that has a device of the kind being tested and logs which one. `TWR_IOS_RUNTIME` chooses deliberately: an exact runtime identifier is used as it is or the run fails with installation guidance; a version that several runtimes share (Xcode 27.2's `iOS-27-2` and the Duo's `iOS-27-2-iPhone19-4`) resolves to the one with a device of that kind, the plain `iOS-<major>-<minor>` runtime for phone and tablet. The QA log records the selected runtime version and build.

Start a debug gateway from your own terminal:

```sh
target/debug/twr gateway --development --pair --allow-terminal --allow-admin
```

On Android, run `adb reverse tcp:47321 tcp:47321`. Pair with `http://127.0.0.1:47321` and the one-use code printed in your terminal. iOS Simulator can reach the Mac's loopback directly. Plain HTTP is permitted only by debug builds and only for loopback. Pairing uses a 12-character, 60-bit code, shown as `ABCD-EFGH-JK23` and accepted in any case with or without the dashes, expiring after five minutes and five incorrect attempts. Anyone who can reach the pairing endpoint can consume those attempts; generate a fresh code if pairing is interrupted. The gateway takes 10 pairing requests a minute from one address (an IPv4 address or an IPv6 /64) and 60 from all, counting pin-proof requests (`/v1/pair/proof`) with them, and answers 429 past them; a pairing request has 35 seconds. An address whose socket upgrades presented 30 unknown tokens in a minute gets 429 until the minute ends. Before a device's socket is authenticated, its connection counts against 16 per address and 128 in all (beyond them a new connection is closed at once), and is closed when it sends nothing within 10 seconds, takes more than 10 seconds over a request head (an idle keep-alive connection included) or is still unauthenticated after two minutes. Run `--pair --pair-only` to create a new code without starting another listener.

## Pairing a phone

On the hub's computer (over SSH, if it's a server), run:

```sh
twr phone
```

It starts the phone gateway if it isn't running and shows a QR code, a one-use code (`ABCD-EFGH-JK23`), the addresses it offers and when the code expires. On the phone, choose **Pair a hub → Scan QR code** and confirm the names. `twr phone` waits until the phone pairs, then prints its name: a name you don't expect means someone else took the code, so revoke it. Ctrl-C cancels the code. In the TUI, `/phone` does the same in a panel (Esc cancels; `c` copies the link). `--read-only`, `--terminal` and `--admin` (and `/phone read-only|operate|terminal|admin`) choose the access the phone gets, as described below; the default is read and operate. `twr phone` refuses an agent, and shows the code only on a terminal (`--json` prints it as JSON lines for a launcher instead).

**No certificate or domain is needed.** The gateway makes its own key the first time it runs (`identity-key.pem`, a P-256 key, with a self-signed certificate it renews itself, in the `mobile` folder of twr's configuration directory, 0600), and the QR code carries that key's fingerprint. The phone accepts only that key, on every address and every connection, and sends nothing (no code, no token) until the hub has proved it holds it. A device answering at one of the addresses with any other key gets "this is another device, not <hub>". The phone shows the fingerprint under the hub's **Key and addresses**.

**Addresses.** The invitation lists up to eight addresses to try: `--address HOST[:PORT]` first (a DNS name or a forwarded port, saved for later), then this machine's public addresses, its tailnet addresses (Tailscale's 100.64.0.0/10 and `fd7a:115c:a1e0::/48`) and its LAN addresses. The phone tries the one that worked last on the network it's on first, the others a quarter of a second later, skips LAN addresses on mobile data, and remembers what worked. While connected, the gateway tells the phone its current addresses, so a new home address or IP needs no new pairing. When the phone changes network (Wi-Fi to mobile data, say), it reconnects at once.

The phone must reach the gateway's port, 47321, at one of those addresses:

- **A server with a public address:** nothing to do on most providers. Where the provider blocks incoming connections (AWS, Google Cloud, Azure and Oracle do by default), allow TCP 47321 in its firewall; with `ufw` on, `sudo ufw allow 47321/tcp`.
- **A computer at home:** works on the same Wi-Fi, and from anywhere over Tailscale or another VPN to that computer. Away from home without one, forward the port on your router and give `--address` (it can't work behind carrier-grade NAT).
- When no address works, the phone says which ones it tried and why (didn't answer, refused, another device's key).

iOS asks once for **Local Network** access the first time the app connects to a LAN address.

**Typed pairing.** Without a camera (or on the phone that runs the SSH session itself), choose **Pair a hub**, enter the hub's address (`192.168.1.20`, `server.example` or `host:port`) and the code. The phone then checks, before it sends the code, that the hub knows the code: the hub answers a challenge with a proof made from it (Argon2id, then HMAC over its key's fingerprint), which nobody without the code can make for another key. The phone pins the key it checked. A mistyped code and someone in the middle look the same: "The code doesn't match the hub at …". Type the address without `https://`: an `https://` address pairs in certificate mode (below), which a hub with its own key refuses, since no phone trusts its certificate; the app then says so, and names the address to type instead. An app older than 0.7.0 asks for a **Hub URL** instead, refuses a plain address ("Please enter a URL") and can't read the QR code of `twr phone`: update it.

If the phone has to go to the background while the scanner is open and Android stops the app meanwhile, the scan still reaches the pairing form when the app comes back.

The QR code and **Copy invitation** carry the same invitation; `twr phone` also prints it as a `twr://pair#…` link, which opens the app's pairing form when tapped. The link holds the one-use code: send it only to your own phone (another app that registered `twr://` could otherwise receive it first; the device name `twr phone` prints shows if that happened).

**The gateway runs on its own.** `twr phone` starts it detached; it keeps running when you log out of SSH, and a hub that starts while a phone is paired (or a code is open) starts it again, listening where it listened when you last ran `twr phone`. Only `twr phone` turns that on: a gateway the desktop app or a bare `twr gateway` starts never does. `twr phone off` stops it and keeps it off, and so does stopping it from the desktop app; `twr phone` turns it back on. `TWR_GATEWAY_AUTOSTART=off` keeps a hub from starting it. Its log is `gateway.log` in the same `mobile` folder. Without `--tls-cert` the gateway listens on all addresses (`0.0.0.0:47321` and `[::]:47321`); `twr gateway --listen` chooses others. `twr gateway` is the gateway itself, in the foreground, for advanced setups.

```sh
twr phone devices          # paired phones
twr phone revoke <id>      # revoke one (its id or the start of it): disconnected at once
twr phone off              # stop the gateway and keep it off
twr phone rekey            # a new key: every phone is revoked and pairs again
```

## A hub with its own certificate

To keep using a certificate the phone trusts (certificate mode, as in earlier releases), run the gateway beside the hub with it:

```sh
twr gateway --listen 0.0.0.0:47321 --tls-cert /absolute/cert.pem --tls-key /absolute/key.pem --pair --allow-terminal --allow-admin
```

Pair with its `https://` address, using the DNS name covered by that certificate. A hub paired this way stays checked against the phone's trusted certificates, and its credentials never move to a pinned key (nor the reverse). No hosted relay is included yet. The gateway reloads its certificate and key when they change, checking every 5 seconds or at once on SIGHUP, with no restart; a renewal it cannot read or load keeps the previous certificate and shows as failed in gateway status. A certificate-mode gateway doesn't start with the hub. `twr gateway` comes with every twr; the desktop bundle also includes it as `twr-mobile-gateway`, which must come from the same build as the bundled CLI and bridge, and Arch installs that command too. On macOS it is available in the app's embedded shell or inside `twr.app/Contents/Resources/bin`.

## Access and revocation

Pairing grants read and operate by default; `--read-only` creates a read-only invitation. With operate a device directs agents, the orchestrator included (with its default full access it runs commands without asking), and changes a thread's or the orchestrator's model and effort: Settings › Agents shows it the orchestrator's model and effort. It also chooses a workspace's first orchestrator (**Choose your orchestrator**, before one has started; `orchestrator.use` with `first`, which the hub refuses once there is one), and leaves switching the orchestrator, a fresh conversation and its access level to admin. The desktop sharing wizard exposes the same access levels. `--allow-terminal` permits remote shells, attach, jobs and interactive CLI flows, and threads whose runtime is a command line (`pty:<command>`, `acp:<command>`, for a new thread, a move or the orchestrator). Without it a device picks only a built-in agent runtime (Claude Code, Codex, Grok Build, with an account) or a `[runtimes.<name>]` preset you configured, or leaves the runtime to the project's. `--allow-admin` permits accounts, boxes, configuration and mode changes, and the hub holds every path to a mode change to it: `twr mode`, a new thread in a mode other than `manual`, `plan`, `read-only` or `dontAsk`, a short command such as "set api to bypass" (refused, nothing sent), the orchestrator acting on the device's message (it is refused the change), and Confirm on a card that changes a mode (the card stays open for you or an admin device). Without admin a device also starts threads only in a configured project, or in a folder or git repository that isn't (and doesn't hold) your home folder and keeps clear of twr's data, `TWR_HOME` and credentials folders such as `~/.ssh`; anywhere else is refused with what to do instead. A folder outside git is fine, such as `~/notes`. Moving a thread to another runtime (yourself, or by asking the orchestrator for a move it would put on a card) and opening or moving a thread outside an account pin need admin the same way. Configuration can name commands the hub runs (such as `[notify] command`), so admin includes command execution and requires `--allow-terminal` (the gateway refuses an invitation with admin but not terminal). The only twr commands the gateway runs for a device outside a terminal are `twr ws list [--json]` (read) and `twr ws new <name>` (operate), exactly so: any other subcommand, flag (`ws list --detail`, which prints every hub's threads and requests as you read them, included) or argument is refused, and the rest of the CLI runs in a remote terminal, which needs terminal. These are owner-granted capabilities: operate can direct agents under the hub's configured permissions, so it is not an OS sandbox or a guarantee that no code runs. The hub validates each device identity, request scope and approval revision. Owner-side pairing cannot be delegated to a device. List or revoke access with `--list-devices` and `--revoke DEVICE_ID`. Revocation disconnects clients and cleans up their remote terminals. The socket upgrade answers 401 only for a token no paired device has, which clients take as revoked; when the device list cannot be read (an I/O error, say), it answers 503 and clients retry, while open sockets and remote terminals stay and their requests are refused until the list reads again. An Origin the gateway does not accept is 403. Forgetting a hub on the phone removes local credentials. Use **Revoke this device** in the connected hub settings to invalidate access on the host too. The desktop command palette includes pairing, listing and revoking devices.

On launch the app connects to the hub it was last connected to, if it is still paired; an unreachable hub opens with its saved history, as tapping **Connect** does. It tries once: if that fails, the hub list shows the error. The hub button in the header leads back to the list (**Switch hub**). Switching hub, Forget and Revoke clear the remembered hub, so the next launch opens the list.

A transcript export is written as plain text to the app's private cache (`exports/`) only for the share sheet: it is deleted when the sheet closes (on Android a minute later, for the app you shared it with to read it), and the folder is emptied at launch and when you forget a hub.

Tokens are stored in iOS Keychain or Android Keystore-encrypted private storage. Tokens stay in native code; the web UI receives metadata only. On Android, none of the app's data goes into a backup or a device-to-device transfer: its Keystore key never leaves the phone, so saved hubs could not be decrypted on a new one. If they can't be (restored from another phone, or the key was lost), Android drops them and says "Saved hubs couldn't be restored on this device; pair again." Gateway companions receive credentials over private stdin rather than process arguments or environment variables. This protects process inspection, not malicious processes with unrestricted access to the same OS user's files; run untrusted agents in appropriate OS isolation.

Uploads are explicit and never sent as messages automatically. Attached files show inside the message box, above the text, as on the desktop: an image as a 64-point tile, any other file as a chip, with progress, cancellation and verified resume, a 25 MiB limit, and no path. The ✕ on each and each chip are 44-point targets, and the files wrap within the box's width. Past two rows they scroll, and sooner on a short screen (a phone sideways with the keyboard open, down to one row), so Send and the model button stay above the keyboard. The next message names them as it is sent. Local and remote-box threads store files in private git-excluded `.twr-uploads` directories under the selected thread's worktree. See [thread attachments](attachments.md) for security checks and restart limits.

Thirty seconds after the app leaves the foreground it closes its hub connection, so the gateway's heartbeats stop waking the radio; returning to the app reconnects. Remote terminals survive temporary connection loss. Mobile controls include Escape, Tab, Control and arrows. A reconnect restores the transcript and terminal history. While the app remains alive, reconnect reuses each pending mutation's original ID and payload. The gateway returns its durable receipt or waits for the original operation, without executing a second copy. Receipts live in the root twr data directory under `mobile/requests`, are bounded and expire after 24 hours. Plain messages also persist in the encrypted outbox across app termination and retain their original IDs for safe retries within 23 hours. Expired or uncertain outcomes require review before a new message is submitted. Other pending operations still require checking hub state after app termination. Gateway restarts end its PTYs; socket reconnects preserve them.

The message field grows with what you write, wrapped lines included, at every text size up to the system's largest: to four lines (three on a very short screen) and never past 40% of the height the keyboard leaves, then the text scrolls inside it. It shrinks again when the text is deleted or sent. Upload, the voice tools and Send stay above the keyboard, on their own row under the message at every width, and what voice is doing shows at the box's foot.

## Voice

On a phone voice is the default input: the **Talk** button, 72 points, in the middle of the
thumb zone ([One screen](#one-screen)), "Hold to talk · tap for hands-free" under it.
**Hold** it to dictate (push to talk, into the message box, which then shows what you said
for you to edit and send; slide off the button before letting go to cancel); **tap** it for
hands-free (only a tap that starts and ends on the button, without wandering; a touch that
began while the phone was reading aloud is Quiet and never starts hands-free). **Dictate**,
beside Talk, dictates with a plain tap (a tap to start, another to add it to the message
box), for a keyboard, a switch or a screen reader that can't hold. Hands-free opens the
**hands-free sheet**,
full screen, for walking: a large orb and the state in words (Listening, Thinking,
Speaking), what you say or what is read aloud in large type, the request that waits as one
large card with its buttons (a spoken answer is never an answer; with **Spoken approvals**
on, a [voice approval](voice.md#confirming-a-spoken-answer) asks in the same card: the
read-back in large type, its countdown, and large **Confirm allow** and **Never mind**
buttons), and ✕ to leave hands-free (as Esc and Android's back
do). While the phone reads aloud the Talk button is **Quiet**, and on the sheet a tap
anywhere but a button is Quiet. The sheet asks the screen to stay awake where the web view
offers it (the Screen Wake Lock API; Android's web view may not, and the screen then sleeps
as usual); the phone can't tell headphones, so the sheet says nothing about them. **Catch me
up** beside Talk asks for a [briefing](voice.md#briefings) of the workspace: it shows in the
conversation (until a new orchestrator conversation starts), a row per thread that opens its
peek, and is read aloud while the Talk row is a
small voice bar (the line said, **Quiet** and **Skip ›**). **Dictate** keeps its place in the
row for a keyboard or a screen reader. **⌨ Type** shows the message box with the voice dock
in it.

Voice is in the **voice dock**, in the message box as on the desktop ([voice.md](voice.md)):
its microphone beside **Send**, its tools after Upload (⌨̸ back to the Talk row, and **Voice
settings**, which on a phone also holds Hands-free, Catch me up and What needs me), and a
row at the box's foot that says what voice is doing (Listening, Thinking, Speaking); its
controls are 44-point targets, icons only, each still named. Its microphone dictates into the current conversation's
message box: tap to talk and tap again to transcribe, or hold and let go. It appends to existing text, focuses the
editor, and waits for you to edit and press **Send**. **Cancel dictation** drops pending
recognition; switching conversations or workspaces drops late results. **Hands-free**
starts a **hands-free conversation** that automatically sends one message per utterance to
the orchestrator and reads its replies aloud, preserving the current draft. The phone's own
recognizer turns speech into text; no audio leaves the phone except to the platform's
recognizer when it is not on the device (below). Dictated drafts keep their spoken origin
through edits and encrypted saves/reloads. On Send, an orchestrator transcript that reads
as an answer or mode change requires **Review in message box**, then another explicit Send;
dictated slash/shell commands also require review. In hands-free, saying only "stop", "pause",
"skip", "repeat" or "stop listening" controls the voice and is never sent. In dictation those
words are literal text. See [voice.md](voice.md) for routing and review details.

| | iOS | Android |
|---|---|---|
| Recognizer | Speech framework (`SFSpeechRecognizer`) from the microphone (`AVAudioEngine`), thread names as contextual strings | `SpeechRecognizer`, thread names as biasing strings on Android 13+ |
| On the device | When the recognizer supports it (`requiresOnDeviceRecognition`); otherwise the audio goes to Apple's servers | With `createOnDeviceSpeechRecognizer` (Android 12+) when the language is installed; otherwise the default recognizer, asked to prefer offline, whose service may use the network |
| Permissions | Speech Recognition and Microphone, asked the first time voice starts | Microphone (`RECORD_AUDIO`), asked the first time voice starts |
| Echo | `.playAndRecord` in `.voiceChat` mode with voice processing: the system's echo cancellation | the recognizer's own audio path; no app-level echo cancellation |
| Voice | `AVSpeechSynthesizer`, or twr's natural voices as audio (`AVAudioEngine`) | `TextToSpeech`, or twr's natural voices as audio (`AudioTrack`) |

Each utterance the phone recognizes has an id, on its `speechStart`, its partial results, its
`final` and a recognition error, and every `final` that has one comes after its `speechStart`;
`status()` says so (`utterances: true`), which [spoken
approvals](voice.md#in-the-apps) need to tell when a confirmation began. A pass that heard
nothing (silence, iOS's "no speech detected", its time running out) gives no `final`; words a
recognizer gives with no start (some Android services skip `onBeginningOfSpeech`) come as a
`final` without an id, a message that never confirms. While twr's own voice plays, hands-free
is deaf (`setDeaf`): the plugin drops the recognition under way, iOS's passes still waiting
for their final result included, so nothing begun before comes back after, and starts a new
pass once it hears again (on Android, the recognizer is cancelled until then).

Active voice status and errors appear in the voice dock, without an idle ready popup.
The dock says whether recognition stays on the device; a denied permission shows how to allow it in Settings. Hands-free ends an utterance after about 2 s of silence, so a pause mid-sentence doesn't send half of it. It doesn't listen while the phone reads a reply aloud, nor for 0.8 s after, so the reply heard back is never sent; while a reply is read the dock's row and its microphone are **Quiet** buttons: tap one to cut the reply short. Hands-free on a phone always stops listening while it speaks: the phone doesn't say what audio route it plays to, so the dock never offers talking over replies (`[voice] listen_while_speaking` is the desktop's). Nor can the app tell whether VoiceOver or TalkBack runs (the web view tells the page nothing), so hands-free turns live reading on as usual; turn it off with `/read off`. If you are already talking when a reply starts, it waits until what you said is sent. Push to talk works while a reply is read: the phone's voice pauses at once. Android has no continuous recognition: hands-free restarts the recognizer after each result, no-match or timeout, with a short pause in which a word can be missed, and some phones play a sound at each restart. By default voice is foreground only: leaving the app stops listening and the voice, and ends a hands-free session; **Keep voice on in the background** can keep it on ([Voice in the background](#voice-in-the-background)). On iOS, voice mode gives the audio session back once it stops listening and speaking, so music or a podcast it paused resumes. A call, Siri or another app's audio ends voice (listening, the voice, the session), and the dock says so; nothing comes back by itself when the interruption ends: start voice again on screen. Plugging in or removing headphones restarts the microphone in hands-free on screen, and ends a push-to-talk recording with what it heard; with twr in the background it ends voice instead (iOS).

### The phone's speaker

A phone can't run `twr speak`, so the gateway runs a speaker for it on the hub's machine. Starting hands-free starts it for the connected workspace and turns live reading on for that phone only (`/read status` lists it as "<device name> phone"; `/read off` turns it off like any speaker, and the next hands-free session turns it on again). It attaches to the hub like `twr speak`, and sends each sentence to the phone, which says it and acknowledges it; controls (pause, skip, stop) act on the gateway's speaker directly, without a hub round trip. Its device id, live switch and the last message it read are the phone's own, in `mobile/speakers/<device>/speech-state.json` under twr's data directory, so it never stands by for the hub machine's own speaker: a TUI on that machine and the phone both read aloud. A sentence waits up to 30 seconds for a lost connection and is said again in full; the speaker ends when the phone stops it, switches workspace, has had no connection for a minute, or is revoked.

### Voices

**Settings › Voice › Read-aloud voice** picks the voice of the phone's speaker for English and for
Spanish; each reply is read with the voice of its language:

- **The phone's own voices.** iOS lists its voices, Premium and Enhanced first (download more in
  Settings › Accessibility › Spoken Content › Voices); Android lists its text-to-speech
  engine's installed voices, and marks "online" those that send the text to their maker's
  servers (Google's) to speak it. The phone says them from the text, as before.
- **twr's natural voices** (Kokoro, Supertonic, Piper: [read-aloud.md](read-aloud.md#twrs-own-voices)).
  A phone can't run them, so the gateway makes them on the hub's computer (`twr voices
  render`, one process whose models stay loaded while used) and sends each sentence to the
  phone as audio: 16-bit mono at 24 kHz, about 48 KB a second while it speaks, in pieces of
  at most 128 KB sent no more than eight seconds ahead of what plays, over the phone's
  authenticated, encrypted connection. Nothing plays on the hub's computer. A model the hub's
  computer doesn't have offers its download there, with its progress, if the device has
  `operate`; otherwise `twr voices install` on that computer. Kokoro and Piper need
  espeak-ng there.
- **Default voice:** the phone's default voice for the message's language.

**Preview** says a sentence with a voice; it stops what the speaker was reading. A natural
voice's sample is the gateway's own sentence: no call sends text to be said. The choice is the
phone's own, kept with its speaker's state on the hub's machine
(`mobile/speakers/<device>/speech-state.json`); the hub machine's `[speech] voice` and
`voices` name that machine's voices and play no part. A speaker that is running reads with a
new choice from its next sentence. `/read voice <name>` still sets the voice of every speaker,
a phone's too, and beats the phone's voice for messages in neither language.

Listening needs only the `read` scope: the speaker carries what the hub's speech feed sends a speaker (the orchestrator's finished messages, and those `/read N` asks for), which a read device can already open. Sending what you say needs `operate`, as typing does; asking the hub to repeat a message (`speech.request`) does too. The phone can only start, stop and control its speaker, acknowledge sentences, and choose and preview its voices: no call takes text, so it can never make the hub or another speaker say anything. The hub refuses `speech.attach` on a device's own connection, so the gateway attaches its speaker as your user, and checks the device's grant and revocation itself.

The desktop app showing a remote hub uses the same speaker ([voice.md](voice.md#where-it-plays)), with two options to `voice-speaker`'s `start`: `kind: "desktop"` names it "`<device>` desktop" instead of "`<device>` phone", and `keep_live: true` leaves the device's live reading as saved instead of turning it on. `op: "status"` returns the speaker's status without changing anything (an older gateway refuses it, which tells an app that it has neither option). The status (`voice-device-speaker` and each call's answer) names the speaker's `device` id on the hub once it has attached, and the hub's `attachment` id of its registration while it is attached, so what the device asks of the hub (`speech.request`, `speech.control`) can name this speaker and no other.

### Voice in the background

By default voice is foreground only: locking the screen or switching apps ends listening and the
voice, and the phone's speaker stops. **Keep voice on in the background** (off by default, kept
on the phone) lets a hands-free session, or a reply being read aloud, go on with the screen
locked or another app open. The switch is in **Settings › Voice › In the background**, shown
only where the phone can do it; turning it on asks for notifications on Android 13 and later,
and Settings says when they are off ("voice goes on, without its notification"). With it off,
voice that was on as twr left the screen stops there, and once twr is back the dock says so in
one line, "Voice stopped when twr left the screen · Settings › Voice can keep it on", until you
dismiss it or start hands-free again. The same line, without the hint, tells of voice that
went on in the background and then ended there (a call, the system).

- **What goes on.** Only what was on when twr left the screen, and only while it stays on: a
  hands-free session keeps listening and sending, and the reply being read (or a briefing) is
  read to its end. The microphone stays on only for a hands-free session you started on screen; a
  push-to-talk recording ends there with what it heard, and nothing starts recording in the
  background (starting voice still needs twr open). Reading aloud merely turned on is not a
  session: reading counts from a reply's first sentence until 15 seconds after its last, so
  when a reply ends with nothing else on, voice in the background ends and the phone may
  suspend twr.
- **What ends it.** ✕ or "stop listening", a recognition error, Stop (the notification's, or
  a media control's: the lock screen, a watch, a headset), a call or another app taking the
  audio: the microphone and the audio stop at once, natively, whether or not the page runs
  then; the phone's speaker stops (later replies are not read until voice is started again on
  screen), twr's own words being said stop, and the phone may suspend twr. Nothing comes back
  by itself after a call. Turning the setting off while voice is on, on screen, ends nothing
  there (voice on screen needs no setting): voice then stops as twr leaves the screen. Whatever ends the page that owns the session ends voice natively too: a reload,
  the web view's process ending (iOS's WebContent process, Android's renderer), the app's
  activity going, or (Android) swiping twr away from Recents.
- **The hub connection** stays open while voice goes on, and closes 30 seconds after it ends,
  as it does when twr leaves the screen. The app follows the plugin's own decision, whichever
  of the plugin's event and the system's app-state change comes first. The hub hears that
  nobody is looking, so notifications are sent as usual.
- **iOS:** `UIBackgroundModes` `audio`. While the microphone is used the audio session is
  `.playAndRecord` in `.voiceChat` mode (Bluetooth HFP, the speaker when nothing is
  connected), and the orange microphone indicator shows; reading aloud alone is `.playback`
  (`.spokenAudio`), so AirPods and other headsets stay on A2DP. Between a reply's sentences
  the playback engine keeps running, silent, so iOS keeps twr running until the next sentence
  comes, for 20 seconds at most; then voice in the background ends. It starts as soon as the
  phone's own voice finishes a sentence, so iOS has no moment without audio to suspend twr in.
  A call or Siri ends voice, and so does an audio route change in the background (a headset
  disconnected with the screen locked): the microphone never opens again there.
- **Android:** a foreground service (`TwrVoiceService`), of type `microphone` while a
  hands-free session listens (Android 11 and later; before, any foreground service may record)
  and `mediaPlayback` otherwise (it drops the microphone type when
  listening ends), started while twr is on screen (Android 14 allows a microphone service only
  then). Its ongoing notification says what voice does and how many requests wait, never
  what they say: "twr is listening · 2 waiting". Its **Stop** ends voice at once, before the
  page hears of it. Voice holds audio focus while it listens or speaks (other apps' audio
  ducks); a call (the phone's audio mode), or another app taking the audio, for good or for a
  while (a navigation prompt, a voice message), ends it, and starting again is yours once the
  audio is back. The one brief loss that goes on is the speech recognizer's own, as each
  recognition pass starts (within 3 seconds).
  Turning the setting on asks for notifications on Android 13 and later, without ending a
  session that is on. Without notifications voice still goes on, but its notification and
  Stop don't show: stop it with the headset's button, by coming back to twr, or from the
  quick settings' list of active apps, which still lists twr. If Android refuses or ends the
  service, voice stops with the app as before.

**Headset controls.** While a hands-free session listens, a reply is being read or twr says
its own words (a briefing, a read-back), and only then, twr takes the media buttons (iOS `MPRemoteCommandCenter`, Android a `MediaSession`,
playing while voice does something and paused while it is idle), so it never takes them from
a music app otherwise. The plugin only reports each press, and only while the session is on;
the page decides (`remoteAction`):

| Press | Does |
|---|---|
| Play/pause | **Quiet** while twr speaks or reads a reply; otherwise hands-free off, or on |
| Pause (the lock screen's, a watch's) | Quiet, or hands-free off |
| Play | nothing (headsets send it as they connect) |
| Held (Android) | push to talk while held, when hands-free is off |
| Stop, the notification's Stop | voice off, natively at once (the page need not run) |

Nothing turns the microphone on from the headset with twr in the background, or within two
seconds of twr falling silent (a Quiet pressed late). A press while no voice session is on
(hands-free, a recording, a reply being read) is ignored. Quiet by a button plays a tick, as
Quiet and Skip on screen do. iOS gives apps no long press of a
headset's button, so there is no push to talk from it there. On Android a wired headset's
hook held is the system's voice assistant, and many Bluetooth headsets keep a long press for
themselves; Android sends the buttons to the app that played audio last, so before twr has
spoken another app's player may still get them. Now Playing (the lock screen, Control Center,
a watch) says "twr" and the state ("Listening"), nothing else.

**Haptics.** The dock plays a tick for Quiet and a briefing's Skip, a firmer one when listening
starts, a success as a spoken answer waits for its confirmation and again when it is taken,
and a warning when it is refused or kept for the screen. `haptic` plays them with `UIImpactFeedbackGenerator` and
`UINotificationFeedbackGenerator` on iOS (allowed while the microphone records), the web view's
`performHapticFeedback` on Android (it follows the phone's touch feedback setting) while twr is
on screen and focused, the vibrator's own short effects otherwise (locked, another app, a prompt
over it).

**Live Activity (iOS).** The app's widget extension (`TwrWidgets`, ActivityKit, iOS 17.4 and
later) shows a hands-free session on the lock screen and in the Dynamic Island: "twr" and
"3 waiting · Listening", with a shape per state, never content. It starts only while
hands-free listens and twr is on screen (iOS requires it): one asked for while hands-free is
still starting (the permission prompts, the microphone opening) starts once it listens, if twr
is still on screen. It follows the dock's state and the
count of requests waiting, and ends with hands-free however that ends, natively too, and when
the page goes away; one an earlier run left is ended at launch. twr renews it every two
minutes while the session lasts: if twr is killed or suspended it goes stale within five and
says "Voice off". Where Live Activities are off it is not shown, and `liveActivity` is false.
Android's equivalent is the background notification. The extension is signed without the
app's entitlements: push signing sets `TWR_PUSH_ENTITLEMENTS`, which only the App target uses
(see [Notifications](#notifications)).

The bridge (`clients/mobile/src/voice.ts`, the adapter's `phone`): `capabilities()`
(`background`, `backgroundEnabled`, `backgroundActive`, `headsetControls`, `headsetLongPress`,
`haptics`, `liveActivity`, and on Android `notifications`); `setBackground(enabled)`;
`show({state, waiting})`, the dock's state (`idle`, `listening`, `thinking`, `speaking`,
`confirming`) and count for the notification and Now Playing, while the adapter tells the
plugin itself whether a session is on (hands-free it started, a reply being read, or twr's
own words being said: a briefing, a spoken approval's read-back);
`haptic(kind)` (`tick`, `listening`, `confirm`, `warning`); `liveActivity.start/update/end`
(`start` is false unless hands-free listens or is starting, and then waits for it;
hands-free ending ends it); `onRemote(command,
source)` (`togglePlayPause`, `play`, `pause`, `stop`, `talkStart`, `talkEnd`);
`remoteState()`, what the adapter knows for `remoteAction(command, now)` (`speaking`,
`handsFree`, `reading`, `recentlySpoke`, `background`; the dock adds `talking`), which maps a
press to what voice does; `onBackground({background, kept})`, where `kept: false` after
`kept: true` means voice ended in the background and the adapter has ended its session and
the phone's speaker; `keepsInBackground()`, the plugin's own word once it has said. When the
plugin ends voice (an `error` with `background` or `interrupted`, a `remote` Stop from the
notification or a media control, voice ending in the background), the adapter ends
hands-free and reading at once, tells the plugin once, and stops the phone's speaker once;
twr's own words still waiting (`say`) reject with `VOICE_ENDED` (`isVoiceEnded`), never
resolve, so a read-back cut off by a call can't open the confirmation window. Otherwise `say`
resolves `completed` once said to its end, and `stopped` when cut short: `stopSaying`, or the
phone's speaker paused, skipped, silenced or stopped; only `completed` lets a read-back open
the window. An utterance the gateway sends while the phone says its own words waits for them
(`voice-speak`, `voice-audio`, in order; one the gateway stops meanwhile goes), and so does
everything it sends while `holdSpeech(true)` holds it, which the page does for a spoken
approval, from its read-back to its end; a hold nothing lets go ends by itself after two
minutes, and the speaker stopping drops what waits. The `error` the page hears keeps
its `background` and `interrupted` flags, so the session ends for good. A `start` that resolves after `stop` or
`cancel` is dropped. The page's side is `clients/shared/phoneControls.ts`: it shows the
dock's state, plays the haptics, keeps the Live Activity and hands each press to the dock's
own actions, following the table above when an adapter has no `remoteAction`. The plugin's own events are `background` and `remote` on its `voice`
listener; recognition's are `speechStart`, `partial`, `final`, `level` and `error`, each but
`level` with its `utterance`, and `setDeaf({deaf})` is its method for going deaf.

Not verified on hardware: real microphone input, recognition, on-device availability, echo cancellation, the platform voices and the playback of natural voices' audio have only been built (iOS Simulator and Android debug builds), not exercised; Simulators and emulators have no usable microphone path in this repository's QA. Neither has a phone's naming of utterances and going deaf, which spoken approvals rely on: that a recognizer's `final` always follows its `speechStart`, that iOS's passes and Android's recognizer give nothing late once deaf, and how often an Android service gives results without `onBeginningOfSpeech` (those can't confirm). Voice in the background has been built and unit tested (`AppTests` `VoiceBackgroundTests`, Android's `VoiceBackgroundTest`, `tests/mobile-voice.test.ts`) and not exercised on a phone, in particular: whether iOS keeps the web view's scripts running in the background while twr's audio runs (the page receives each sentence and sends each utterance; if WebKit suspends it, voice stalls until twr is back on screen, and the fix is to move that loop into the plugin), recognition with the screen locked on both platforms, the switch between the call and media audio routes, calls and other apps' audio interrupting voice (iOS interruptions, Android's audio focus and audio mode, including whether the speech recognizer's own brief focus loss comes within 3 seconds of each pass starting, as assumed: later, hands-free would end as for another app), a reload or a renderer crash ending voice, swiping twr from Recents, the Bluetooth and AirPods routes and their buttons, Android's routing of media buttons, battery use, and the Live Activity on a real lock screen, including going stale (the extension builds and embeds for the Simulator; a store build needs its App ID, `tools.twr.mobile.widgets`, which Xcode's automatic signing creates).

## Notifications

**Test notification** in Remote hub settings exercises the native system notification and tap routing without paid credentials. Remote background push requires Apple or Firebase configuration; a local notification test does not prove APNs/FCM delivery.

For Android, add the ignored `clients/mobile/android/app/google-services.json` from a Firebase Android app matching `tools.twr.mobile.dev`. For iOS, use a push-capable Apple team and a local copy of `clients/mobile/ios/push.local.example.xcconfig`; add `DEVELOPMENT_TEAM = YOUR_TEAM_ID` there, then run `npm --prefix clients run mobile:ios:push`. Debug Xcode builds include the local file when present. This opt-in sets `TWR_PUSH_ENTITLEMENTS`, which only the App target signs with (the `TwrWidgets` extension never gets the app's entitlements; `ios-build.mjs` refuses a local file that still sets `CODE_SIGN_ENTITLEMENTS`), and the sandbox `aps-environment`; the default simulator build intentionally omits them. For distribution, set `TWR_APNS_ENVIRONMENT = production` and the gateway APNs `sandbox` value to false, then sign with the corresponding distribution profile. Do not commit signing keys or provisioning files.

The gateway accepts `--push-config /absolute/push.json`. That file and any private keys must be owned by you with mode 0600. Example structure:

```json
{
  "apns": {
    "key_file": "/absolute/AuthKey.p8",
    "key_id": "YOUR_KEY_ID",
    "team_id": "YOUR_TEAM_ID",
    "topic": "tools.twr.mobile.dev",
    "sandbox": true
  },
  "fcm_service_account": "/absolute/firebase-service-account.json"
}
```

Omit either provider if unused. Enable remote push in the app after configuring it. Registration is scoped to a device and workspace. After opt-in, the active hub refreshes its registration, without prompting again, each time a workspace connects (the first connection, switching workspace in the app, and every reconnect) and on foreground resume, so every workspace you open on the phone can notify it. Token-change events also update the active opted-in hub; a closed hub client cannot submit late requests through another hub’s connection. Device grants hide admin sections and disable terminals when those capabilities were not granted. Notifications use the shared attention policy, hold delays and rate gap; resolved requests are suppressed and active foreground viewers are excluded. Payloads contain routing metadata, not prompts, tool commands or request summaries. Tapping opens Needs you; notification buttons never approve a request. A notification's **Brief me** button opens the conversation instead and asks for a briefing there, read aloud ([briefings](voice.md#briefings)). It is on the app's local notifications, on iOS remote pushes (their APNs payload names the app's category, `aps.category` `twr-attention`) and on Android's relay of a push that arrives while the app is open. A push that arrives while the Android app is in the background or not running is shown by the system from its FCM `notification` block, without Brief me: a data-only message, which the app would post with the button, would not be shown at all once the app is not running. Opening the app or tapping a notification removes twr's delivered notifications, and a new push for a hub's workspace replaces the one still shown: APNs `apns-collapse-id` and `thread-id` and the FCM `tag` are a hash of the gateway id and workspace, which carries no content.

Dark is the first-launch default. Appearance controls in the hub sheet and pairing screen are local preferences available to every device scope; they do not require hub admin access. Native system bars and backgrounds follow Dark, Light and System. The phone app shares the desktop app's stylesheet, and its [contrast](desktop.md#workflows-and-cli-coverage): in Dark and Light every control's edge and state reads at 3:1 against what is beside it (fields, the message field, checkboxes and switches, the Talk button and the ⌨ Type pill, the Needs you badge, the selected segment, the pressed Ctrl key above the terminal, the focus ring). Keyboard-visible layouts hide the Talk row and retain a reachable dismiss-keyboard control.

## Publishing

The store builds are separate from the development builds:

| | Development build | Store build |
|---|---|---|
| Application id | `tools.twr.mobile.dev` | `tools.twr.mobile` |
| Made by | `npm run mobile:android`, `npm run mobile:ios` (Debug) | `npm run mobile:release:android`, `npm run mobile:release:ios` (Release) |
| Remote push | Yours to configure ([Notifications](#notifications)) | None: no push entitlement or Firebase app, and the app shows no **Enable remote push** |
| Plain HTTP to the phone itself | Allowed | Refused |

Both can be installed on one phone; each keeps its own hubs and data. A store build has no remote push because only its publisher's Apple and Firebase keys can reach it, and a gateway you host has none of them: its notifications arrive while the app is connected. `npm run mobile:build:store` is the web layer of a store build (`TWR_MOBILE_APP_ID=tools.twr.mobile`, `VITE_TWR_REMOTE_PUSH=0`); the two release commands run it first.

The version is the clients' (`clients/package.json`). The build number both stores want to grow with every upload is made from it: 0.4.0 is 40000, and `TWR_MOBILE_BUILD_NUMBER` (0 to 99) is added to it for another upload of the same version (`node mobile/scripts/build-number.mjs` prints it).

### Android

`npm run mobile:release:android` writes `clients/mobile/android/app/build/outputs/bundle/release/app-release.aab`. It is signed when `TWR_ANDROID_KEYSTORE` names a keystore file, with `TWR_ANDROID_KEYSTORE_PASSWORD`, `TWR_ANDROID_KEY_ALIAS` and `TWR_ANDROID_KEY_PASSWORD`; without them it is unsigned, which is what CI compiles. The keystore is the upload key: Google Play signs what phones install with its own key (Play App Signing). Make one once and keep it and its passwords outside the repository:

```sh
keytool -genkeypair -keystore ~/.config/twr-release/android-upload.jks -alias upload -keyalg RSA -keysize 4096 -validity 10000
```

A local `google-services.json` made for `tools.twr.mobile.dev` stops a release build, which looks in it for `tools.twr.mobile`: move it aside for the release build.

### iOS

`npm run mobile:release:ios` archives the Release configuration, signs it with Xcode's automatic signing for the team in `TWR_IOS_TEAM_ID`, and exports an `.ipa` to `clients/mobile/ios/App/output/`. After `npm run mobile:build:store`, `node mobile/scripts/ios-release.mjs --upload` sends it to App Store Connect instead, and `--check` archives without signing, with no Apple account. On a Mac whose Xcode is signed in to the team nothing else is needed. Elsewhere an App Store Connect API key signs and uploads: `TWR_ASC_KEY_PATH` (the `.p8` file, an absolute path), `TWR_ASC_KEY_ID` and `TWR_ASC_ISSUER_ID`. The app's record, with the bundle id `tools.twr.mobile`, has to exist in App Store Connect before the first upload.

`Info.plist` declares `ITSAppUsesNonExemptEncryption` false: the app's only encryption is the system's (HTTPS, the Keychain, CryptoKit for its own files). Review that declaration if the app ever ships encryption of its own.

### From GitHub

`.github/workflows/mobile-release.yml` makes both store builds from `main`, by hand: `gh workflow run mobile-release.yml --ref main -f build=0`. Its jobs run in the protected `release` environment and wait for a maintainer's approval. The Android job keeps the signed bundle as the `twr-android-release` artifact, to upload in the Play Console, where a new app's first bundle has to be uploaded by hand. The iOS job uploads to App Store Connect, where the build appears in TestFlight once processed. The environment's secrets:

- `ANDROID_UPLOAD_KEYSTORE` (the keystore file in base64), `ANDROID_UPLOAD_KEYSTORE_PASSWORD`, `ANDROID_UPLOAD_KEY_ALIAS`, `ANDROID_UPLOAD_KEY_PASSWORD`.
- `APPLE_TEAM_ID` (the desktop app's signing uses it too), `ASC_API_KEY` (the contents of the `.p8` file), `ASC_API_KEY_ID`, `ASC_API_ISSUER_ID`. The key needs a role that may create signing certificates and upload builds (Admin does).

A job whose secrets are missing fails and names them.

### Not verified

The signed paths have not run with real credentials: Xcode's signing and the upload to App Store Connect, the workflow, and a bundle accepted by Google Play. What has run: the store web layer, a release bundle signed with a throwaway key (application id `tools.twr.mobile`, version code 40003 for build 3), and an unsigned archive of the iOS Release configuration.

Both stores also ask for things outside the repository: a privacy policy ([privacy.md](privacy.md)), screenshots, the stores' own privacy forms, and a way for their reviewers to use an app that does nothing until it is paired with a hub.

## Verification status

Pairing by key is checked without a phone in three places:

- `clients/scripts/real-gateway-qa.sh` pairs the desktop's transport with a real `twr gateway` in a scratch home on loopback, from a scanned invitation and by typed address, and opens the socket by pin.
- `clients/mobile/android/scripts/test-pinning.sh` runs the Android pairing classes' JUnit tests (the shared vectors, a TLS 1.3 server with a self-signed key, the pinned OkHttp client) with plain `javac`, and Gradle's `testDebugUnitTest` runs them in CI.
- `clients/mobile/ios/scripts/test-argon2.sh` checks the iOS app's Argon2id against the vectors with the host's C compiler.

Not yet verified for pairing by key: the Swift code (it hasn't been compiled since the change: Xcode and `AppTests` will), the Android plugin on a device or emulator, and real phones on mobile data.


Remote push can be disabled for a hub from its settings. Forget unregisters this device's push tokens when the hub is reachable; if it is offline, the app warns that host-side revocation is still needed. Forget and Revoke both remove that hub's local drafts and editor sessions.

Uploads support ordinary directories as well as Git worktrees. They are limited to 25 MiB per file, four pending uploads and 128 MiB per device over ten minutes. Cancelled uploads, failed commits and expired pending uploads return their reservation; cancelling an already committed file does not. Requests over 2 MiB are rejected locally with a size error, and gateway responses over 16 MiB return a bounded error instead of repeatedly reconnecting.

Android API 36 ARM64 phone and Pixel Fold emulator QA passes real native pairing/storage, device identities, direct chat, approvals, uploads, remote PTYs, reconnect/history, request deduplication and actual Android system notification delivery/tap routing. Cover, unfolded, half-open book and horizontal fold transitions preserve drafts. Additional regression QA verifies ordered keystrokes, 3 MiB output without a full reconnect, a lost mutation reply recovering exactly once, scope-aware controls and cross-hub notification routing. `clients/mobile/scripts/android-qa.mjs` runs against a disposable real Rust hub and fake runtime; use `TWR_ANDROID_SERIAL` to select the emulator and `TWR_SYSTEM_PICKER_QA=1` for the actual document-picker test.

Native iPhone, iPhone Duo and iPad integration passes in the Simulator runner (phone/tablet with Xcode 27.2 and runtime 27.2, Duo with Xcode 27.1 and runtime 27.1): Keychain pairing, streaming, revision-bound approvals, uploads, ordered terminal input, a real TCP disconnect/reconnect and a socket surviving beyond 40 seconds. Dark, Light and System native appearance cases pass. Separate Upload/Send hit targets and actual compact-layout sending are verified in native WKWebView. The Duo test dispatches real Simulator hinge events and requires two stable CoreMotion readings before checking viewport changes, UIKit reserved regions, dialogs and preserved drafts.

Review loops run on the phone in both suites (`clients/mobile/scripts/loop-qa.mjs`), against the fixture hub with a fake thread and a fake Codex reviewer: the Review loop button on the card and the report, the setup card as a sheet (a tap in its first 600 ms answers nothing; it traps focus and gives it back), the editor, a running loop's chip and inspector with Pause, Resume and Stop, its end, a second run without a card, Settings › Loops, no start or answer while offline, and a `read` device that sees all of it and changes nothing. Then `remoteLoopQA` restarts the fixture hub with a runner listener, box `lab`'s token and three ACP presets on the scripted ACP agent of the hub's tests, and drives loops on box `lab`, a dial-in `twr runner` on the same machine with its own fake Codex and Claude Code: the setup card naming the box when its reviewer is not installed there, a saved reviewer account the box does not use coming back on the card, the runner stopped during a review run (the chip and the inspector say the loop waits on box `lab`, a screen reader hears it once, the controls still work, and the wait shows again after the app's own reconnect and a reload), the runner started again (the loop goes on from the same round and ends), an implementation loop on the box sent with the `↻` switch (Run as loop) on, and no start while the box is away (the `↻` switch is off and says why); then an ACP preset as the reviewer: the pickers of the setup card, Settings › Loops and a project's editor (the preset that reviews with its mode, models and efforts, the others disabled and named with why), the card's warning, a loop on it to its end, and the preset removed from the config. Each step saves full-screen PNGs in light and dark (the sheet and editor also sideways and at the largest text) to `TWR_LOOP_QA_SHOTS` (default `clients/test-results/loops`), and fails on what an audit of the screen finds: an unnamed control, a target under 44 points, low contrast, clipped text, a control under a system area or a sheet under the Talk row. On iOS the host drives XCTest's `testReviewLoops` and its taps are the page's own events (an app-hosted XCTest cannot touch the screen); on Android they are `adb` taps. `TWR_IOS_LOOP_ONLY=1` runs only the loop test. After the loops, the same audit covers the surfaces every screen shares (`surfacesQA`): the thread cards in several colours, a thread's details, the conversation's header and the whole composer with a draft and the keyboard open, in portrait, sideways, at the largest text and, on Android, at 390 and 360 points (`wm size`), saved as `<platform>-surfaces-*.png`. At each of those the composer also gets a message that wraps and a long one: the field must grow with the wrapped lines, stop at its cap and scroll inside, shrink back when the text goes, and keep every control above the keyboard; the iOS Simulator shows no software keyboard, so there the composer gets the height a keyboard leaves. `TWR_SURFACES_QA_ONLY=1` runs only that audit (on iOS with `TWR_IOS_LOOP_ONLY=1`). A loop's end shows on its card and in the inspector (an implementation loop's commits, then `not committed: …` for any repository that was not); it sends no phone notification, since mobile push covers requests only. The phone suites do not drive an implementation loop yet: its surfaces are covered by the unit tests and the desktop's `scripts/loops-integration.mjs`, which share the phone's code.

Credential-free iOS notification QA uses provisional authorization and verifies the native plugin callback against the notification actually delivered to Notification Center. A real iOS Notification Center tap is not automated in this suite; Android system notification delivery and tap routing are tested. Production APNs/FCM delivery, store signing, physical-device behavior and battery/power remain unverified until the appropriate credentials and hardware are available. Local iOS development still requires a full Xcode installation; the repository's Simulator QA runs in CI.

## Shared desktop and mobile improvements

The desktop [remote setup wizard](remote-clients.md) creates expiring QR invitations; mobile can scan them or use manual pairing. Both clients share grouped attention, conversation search, [layout and encrypted offline recovery](desktop.md#layout-and-offline-recovery), attached files in the message box, the model picker, the usage limits (`/usage`, the gauge in the header, and **Usage limits** in the **⋯** menu), and [loops](desktop.md#loops): the Review once and Review loop buttons, Run as loop (on a phone a `↻` switch beside Send), the loop chip, the inspector's Loops section with **Review loop**, **Review once** and **Implementation loop…**, the New thread form's **Run as an implementation loop** switch, the setup card (a sheet on a phone, with **Run without a loop** when it holds a task, whose text scrolls inside it, and a **Sweep** row when the hub audits the sweep), the sweep's audits listed in the inspector like rounds, **Open report** (the loop's `report.md`, read through the hub and shown in a sheet on a phone, since a phone cannot open the hub's files; a `read` device can open it too) and Settings › Loops. Starting or controlling a loop, answering its setup card and saving loop settings need `operate` and a live connection. On a phone the inspector (the [thread drawer](desktop.md#the-thread-drawer), a sheet from the bottom with its Transcript and Details & loops tabs) covers the conversation, so a notice such as `api started a review loop` shows at the top of the inspector, in its flow, rather than as a toast over its controls. Settings for appearance, density and text are available to read-only devices without granting hub administration.

On a phone the app has one header, as on the desktop ([The header](desktop.md#the-header)): the place (the hub's name and the workspace menu as one pill; the workspace's `⚠` count is the badge's), who you talk to when it is a thread (its conversation in its colour, with the back arrow; the orchestrator's name is for screen readers only), the Needs you badge and the **⋯**, whose sheet holds the conversation's actions (Show tool calls, Show reasoning, Export conversation, Model & runtime…, which opens the model picker's sheet, Usage limits and a thread's less common actions) with **New thread**, **Needs you**, **Search conversations**, **Thread grid** and **Open shell**, then the sidebar ([One screen](#one-screen)). **Commands** is in the ⋯ sheet, at the foot of the navigation. The usage gauge is in **Usage limits**.
