# Install

twr is one binary, `twr`. It runs on Linux (x86_64, aarch64) and macOS (Apple silicon, Intel). macOS is built and tested in CI, but has had less hands-on use than Linux so far. Windows is unsupported. WSL2 runs Linux binaries, but twr is untested there. It needs git and at least one agent CLI: `claude` (Claude Code 2.1.110 or newer), `codex` or `grok`. Sign in with each agent's own CLI first. twr never runs a login by itself and never sees your keys; on a remote box, `twr box login <box> <agent>` starts the agent's own login in your terminal ([runners.md](runners.md#log-an-agent-in-on-a-box)). [runtimes.md](runtimes.md#what-has-been-checked-against-the-real-clis) lists the versions twr was checked against.

## The install script

```sh
curl -fsSL https://twr.tools/install.sh | sh
```

`twr.tools` serves the `install.sh` of this repository's `main` branch (`twr.codes` redirects there).

For the desktop app, add `--desktop`: `curl -fsSL https://twr.tools/install.sh | sh -s -- --desktop` ([Desktop app](#desktop-app)). The rest of this section is about the CLI.

The script is also in the repository, and you can fetch it from GitHub instead:

```sh
curl -fsSL https://raw.githubusercontent.com/ignaval/twr/main/install.sh | sh
```

To read the script before it runs, or to check its signature first ([Checking the signature](#checking-the-signature)), download it to a file and run that file with `sh`.

The script picks the release build for your machine, checks it against the release's `sha256sums.txt` and installs it for the current user, without sudo. On Apple silicon it installs the native build even when the shell runs under Rosetta. With `gh` signed in to github.com it downloads through `gh release download -R github.com/ignaval/twr`. Otherwise it uses curl, over https only (TLS 1.2 or newer), or, without curl, wget with its own defaults. A `file://` base in `TWR_DOWNLOAD_URL` is copied directly and needs neither.

`sha256sums.txt` is signed. The script holds the release public key (the one in [`release/signing-key.pub`](../release/signing-key.pub)) and checks `sha256sums.txt.sig` with `openssl` when the `openssl` on your machine can verify Ed25519 signatures (OpenSSL 3.0 or newer). It tests that first on a signature built into the script. If it can, a missing or bad signature stops the install: every release is signed, so either means the release's files were changed or are incomplete. If it can't (macOS ships LibreSSL, which can't), it checks a second signature instead (next paragraph). With no `openssl` that checks either, the script prints `the checksums were not signature-checked` and goes on: the checksums then guard against a broken download, not against a changed release. `twr update` checks the signatures itself, with the key built into twr, whatever `openssl` you have.

The script holds a second release key, ECDSA P-256 (`release/signing-key-p256.pub`), which LibreSSL can check. A release after v0.3.0 also carries `sha256sums.txt.p256.sig`, and where `openssl` can't verify Ed25519 the script checks that signature instead, the same way: a missing or bad one stops the install. v0.3.0 and older releases have no P-256 signature, so on a Mac without OpenSSL 3 the script refuses them; install one of those with OpenSSL 3 on your `PATH`, or by hand ([Release builds](#release-builds)).

`sha256sums.txt` starts with a line naming its release, `# twr release v0.2.0`, signed with the rest. The script refuses checksums that name another release than the `TWR_VERSION` you asked for, so the signed files of an older release can't pass for the one you named. `twr update` checks the same, and also that the release's `install.sh` is the one `sha256sums.txt` lists.

It reads these environment variables:

| Variable | Default | Effect |
|---|---|---|
| `TWR_VERSION` | the latest release | install this release, e.g. `v0.2.0`; needed for a prerelease |
| `TWR_INSTALL_DIR` | `~/.local/bin` | where `twr` goes; a relative path is taken from the current directory. Write `$HOME`, not a quoted `~`, which the script refuses |
| `TWR_DOWNLOAD_URL` | GitHub | a base URL with `twr-<target>.tar.gz`, `sha256sums.txt` and `sha256sums.txt.sig`, or `file:///tmp/release` for a local directory. Any scheme curl or wget fetches is used as you give it, `http://` included |
| `TWR_REQUIRE_SIGNATURE` | unset | `1`: stop when the signature can't be checked (no `openssl` that verifies Ed25519, nor P-256 when the script holds a P-256 key), except with `TWR_SHA256SUMS_FILE`, which the caller (`twr update`) has verified |
| `TWR_SHA256SUMS_FILE` | unset | use this `sha256sums.txt` instead of downloading it, and skip the signature check, even with `TWR_REQUIRE_SIGNATURE=1`: the caller (`twr update`) passes the one it verified |
| `TWR_UPDATE` | unset | `1` when `twr update` runs the script: it says "Updating" and leaves out the advice for a first install |

Put the variable before `sh`: `curl -fsSL https://twr.tools/install.sh | TWR_VERSION=v0.2.0 sh`.

The script copies the new binary into the install directory under a temporary name and runs `twr --version` from there. Only if that prints its version and exits successfully does it rename the new binary over the old one, so a running `twr` keeps working. If the binary doesn't run, or the download, checksum or copy fails, or the script is interrupted, the script removes the temporary file and the old `twr` stays. If the install directory isn't on your `PATH`, the script prints the line to add to your shell's startup file. If another `twr` comes first on your `PATH`, for example one from `cargo install`, it says so.

## Release builds

Each release has four archives, a checksum file (of the archives and `install.sh`), the release's `install.sh`, and an Ed25519 signature of the checksum file and of `install.sh` (`sha256sums.txt.sig`, `install.sh.sig`: base64 of the raw 64-byte signature):

| Archive | Platform |
|---|---|
| `twr-x86_64-unknown-linux-musl.tar.gz` | Linux x86_64, static |
| `twr-aarch64-unknown-linux-musl.tar.gz` | Linux arm64, static |
| `twr-aarch64-apple-darwin.tar.gz` | macOS on Apple silicon, 11.0 or newer |
| `twr-x86_64-apple-darwin.tar.gz` | macOS on Intel, 11.0 or newer |

Each archive holds the `twr` binary, `LICENSE`, `NOTICE`, `THIRD-PARTY-LICENSES.html` (the licences of the code compiled into twr), `README.md` and the `docs/` directory, without the maintainers' scripts in `docs/tools`. To install by hand, download your archive and `sha256sums.txt` into one directory and check the archive. On Linux:

```sh
sha256sum -c sha256sums.txt --ignore-missing
```

On macOS, which has `shasum` instead:

```sh
grep ' twr-aarch64-apple-darwin.tar.gz$' sha256sums.txt | shasum -a 256 -c
```

Use `twr-x86_64-apple-darwin.tar.gz` on Intel. Then unpack it with `tar -xzf` and put `twr` on your `PATH`.

The macOS builds are not signed or notarized by Apple. An archive downloaded with a browser carries the quarantine flag, and Gatekeeper then refuses to run `twr`. Remove the flag from the unpacked binary:

```sh
xattr -d com.apple.quarantine twr
```

`curl` sets no such flag, so the install script and `twr update` don't need this.

### Desktop app

Stable releases also carry the desktop app, built from the same commit. The install script
installs it with `--desktop`:

```sh
curl -fsSL https://twr.tools/install.sh | sh -s -- --desktop
```

That installs the app, not the `twr` command: the app runs its own copy of the engine. To use
twr in a terminal too, run the script without `--desktop` as well. What it installs depends on
the machine:

| Machine | What the script installs | Updates |
|---|---|---|
| Mac with Apple silicon, macOS 13 or newer | `twr.app` from the disk image, into `/Applications`, or `~/Applications` when you can't write to `/Applications` | [see below](#the-mac-app) |
| Arch Linux, Omarchy and other Arch-based systems | the Arch package, with `sudo pacman -U` | the app tells you; run the script again |
| Debian, Ubuntu 22.04 or newer | the `.deb`, with `sudo apt-get install`, which installs what it depends on too | the app tells you; run the script again |
| Other x86_64 Linux (glibc 2.35 or newer) | the AppImage, as `~/.local/bin/twr-desktop`, with its icon and a launcher entry | itself |

On Arch and Debian it says that it needs root before it runs the package manager with `sudo`,
which asks for your password; the package manager asks its questions in your terminal. It
doesn't replace `twr-desktop-bin`, the AUR package, which your AUR helper updates. On macOS
it stops while `twr.app` is running, and it copies the new app beside the old one before it
replaces it. The AppImage needs FUSE 2 (`libfuse.so.2`), and the script says so when it's
missing. Intel Macs and arm64 Linux have no desktop app.

The script checks the desktop files the way it checks the CLI. `desktop-sha256sums.txt` must
carry a valid signature (`desktop-sha256sums.txt.sig`, or, where `openssl` can't check
Ed25519, `desktop-sha256sums.txt.p256.sig`), must name the release you asked for on its
`# twr desktop release <tag>` line, and must list the file the script downloaded with the
checksum it has. Otherwise nothing is installed. Releases after v0.4.0 carry the P-256
signature, so on a Mac without OpenSSL 3 the script refuses v0.4.0: put OpenSSL 3 on your
`PATH` (`brew install openssl@3`), or install that release by hand. It reads `TWR_VERSION`,
`TWR_DOWNLOAD_URL` (a base with `desktop-sha256sums.txt`, its signatures and the installer)
and `TWR_REQUIRE_SIGNATURE` as for the CLI, and two more:

| Variable | Default | Effect |
|---|---|---|
| `TWR_DESKTOP_DIR` | `/Applications` or `~/Applications` (macOS), `~/.local/bin` (AppImage) | where `twr.app` or the AppImage goes; not used for the Arch and Debian packages |
| `TWR_DESKTOP_PACKAGE` | this machine's | `dmg`, `pacman`, `deb` or `appimage`: install that instead, for example `appimage` on Arch or Debian to install without `sudo` |

#### With a package manager

- **Arch and Omarchy, from the AUR:** `yay -S twr-desktop-bin`, or in Omarchy's menu
  **Install › AUR**, then search for `twr-desktop-bin`. It updates with the rest of the
  system (`yay -Syu`, or Omarchy's **Update**). It installs the same files as the Arch
  package below and replaces it. The AUR package is not published yet; until it is, use the
  install script or the Arch package.
- **macOS, from Homebrew:** `brew install --cask ignaval/twr/twr` installs the app, which
  then updates itself, and `brew install ignaval/twr/twr` the `twr` command, which
  `brew upgrade` updates (`twr update` leaves a Homebrew install alone). The tap is
  [ignaval/homebrew-twr](https://github.com/ignaval/homebrew-twr), which each stable release
  updates. A twr.app installed another way stops the cask; `--force` replaces it.

#### By hand

| File | Platform |
|---|---|
| `twr-<version>-arm64.dmg` | macOS on Apple silicon, 13 or newer |
| `twr-<version>.AppImage` | Linux x86_64 (glibc 2.35+), any distribution |
| `twr-desktop_<version>_amd64.deb` | Debian, Ubuntu 22.04 or newer |
| `twr-desktop-<version>-1-x86_64.pkg.tar.zst` | Arch Linux, Omarchy |

The `.deb` and the Arch package install with your package manager
(`sudo apt install ./twr-desktop_<version>_amd64.deb`,
`sudo pacman -U twr-desktop-<version>-1-x86_64.pkg.tar.zst`). `desktop-sha256sums.txt` lists the
desktop files' checksums ([Checking the signature](#checking-the-signature)). The app updates
itself or tells you how to, depending on how it was installed. See
[desktop updates](desktop.md#updates).

#### The Mac app

Since v0.5.0 the app is signed with a Developer ID (`Developer ID Application: CGIS LLC
(2Y7V6VN3NL)`) and notarized by Apple, with the ticket stapled, so it opens without
Gatekeeper's warnings however you downloaded it: macOS asks only whether to open an app
from the internet. It updates itself: it downloads a new release in the background and
installs it when you choose **Restart to update** or quit ([desktop updates](desktop.md#updates)).

v0.4.0 and older were signed ad hoc. Those don't update themselves, and Gatekeeper blocks
one downloaded with a browser until you choose **Open Anyway** in System Settings › Privacy &
Security. To move from one, install the new release once with the install script or the disk
image. The signature changes, so macOS asks again for the microphone (voice mode) and the
other permissions you gave the app, and may ask once to let twr use its `twr Safe Storage`
keychain item: choose **Always Allow**.

### Checking the signature

The checksums are only as good as the file they come from. To check that `sha256sums.txt` is the one the release workflow signed, save the release public key, [`release/signing-key.pub`](../release/signing-key.pub) in the repository, as `signing-key.pub`, download `sha256sums.txt.sig` next to `sha256sums.txt`, and run, with OpenSSL 3.0 or newer:

```sh
openssl base64 -d -A -in sha256sums.txt.sig -out sha256sums.txt.sig.bin
openssl pkeyutl -verify -rawin -pubin -inkey signing-key.pub \
  -sigfile sha256sums.txt.sig.bin -in sha256sums.txt
```

It prints `Signature Verified Successfully`. `install.sh` and `install.sh.sig` check the same way. macOS's `openssl` is LibreSSL, which can't do this; install OpenSSL 3 (for example with Homebrew) or check on a Linux machine. A release that carries `sha256sums.txt.p256.sig` (those after v0.3.0) can be checked with LibreSSL too, against `release/signing-key-p256.pub` saved as `signing-key-p256.pub`:

```sh
openssl base64 -d -A -in sha256sums.txt.p256.sig -out sha256sums.txt.p256.sig.bin
openssl dgst -sha256 -verify signing-key-p256.pub \
  -signature sha256sums.txt.p256.sig.bin sha256sums.txt
```

It prints `Verified OK`.

The releases also carry build provenance attestations, from v0.2.0 on, so the GitHub CLI can check that an archive was built by the release workflow from this repository:

```sh
gh attestation verify twr-x86_64-unknown-linux-musl.tar.gz --repo ignaval/twr \
  --signer-workflow ignaval/twr/.github/workflows/release.yml
```

The desktop files are covered the same way from the first release after v0.3.0. `desktop-sha256sums.txt` starts with `# twr desktop release <tag>` and is signed with the same key, in `desktop-sha256sums.txt.sig` (and, after v0.4.0, with the P-256 key in `desktop-sha256sums.txt.p256.sig`, which LibreSSL checks as above); each installer it lists has a build provenance attestation:

```sh
openssl base64 -d -A -in desktop-sha256sums.txt.sig -out desktop-sha256sums.txt.sig.bin
openssl pkeyutl -verify -rawin -pubin -inkey signing-key.pub \
  -sigfile desktop-sha256sums.txt.sig.bin -in desktop-sha256sums.txt
sha256sum -c desktop-sha256sums.txt --ignore-missing
gh attestation verify twr-<version>.AppImage --repo ignaval/twr \
  --signer-workflow ignaval/twr/.github/workflows/release.yml
```

On macOS, check the disk image with `grep ' twr-<version>-arm64.dmg$' desktop-sha256sums.txt | shasum -a 256 -c`.

## The latest dev builds

Pushes to `dev` build twr between releases, and CI republishes each build on a pre-release with a fixed tag, so every package below has one link that always serves the latest build from `dev`: `cli-dev`, `desktop-dev` and `android-dev` on the [releases page](https://github.com/ignaval/twr/releases). Each pre-release's notes name the commit and the CI run it was built by. A build is published only when its own jobs passed, and never over a newer one. None of them are releases: `twr update`, `install.sh` and the desktop app's updater follow the latest release only, and leave a dev build as it is until a newer release is out. A running hub, and a running phone gateway, keep their version until you restart them (`twr hub stop`; `twr phone off`, then `twr phone`).

| | Link | Published by |
|---|---|---|
| Linux CLI, x86_64 | <https://github.com/ignaval/twr/releases/download/cli-dev/twr-x86_64-unknown-linux-musl.tar.gz> | `ci.yml`, `Publish the dev CLI` |
| Linux CLI, aarch64 | <https://github.com/ignaval/twr/releases/download/cli-dev/twr-aarch64-unknown-linux-musl.tar.gz> | ditto |
| Desktop, macOS (Apple silicon) | <https://github.com/ignaval/twr/releases/download/desktop-dev/twr-arm64.dmg> | `desktop-dev-release.yml`, after a passing Desktop run |
| Desktop, Arch package | <https://github.com/ignaval/twr/releases/download/desktop-dev/twr-desktop-x86_64.pkg.tar.zst> | ditto |
| Desktop, Debian package | <https://github.com/ignaval/twr/releases/download/desktop-dev/twr-desktop_amd64.deb> | ditto |
| Desktop, AppImage | <https://github.com/ignaval/twr/releases/download/desktop-dev/twr-x86_64.AppImage> | ditto |
| Desktop, portable Linux | <https://github.com/ignaval/twr/releases/download/desktop-dev/twr-desktop-linux-x64.tar.gz> | ditto |
| Android app | <https://github.com/ignaval/twr/releases/download/android-dev/twr-dev.apk> | `mobile.yml`, `Publish the dev APK` |

`.github/scripts/dev-release.sh` does the publishing for all three. There is no iOS dev build: an iPhone installs only builds signed by an Apple team, and `mobile-release.yml` sends store builds to TestFlight by hand ([mobile.md](mobile.md#publishing)). The CI runs also keep the same files as artifacts (`twr-cli-<target>`, `twr-desktop-*`, `twr-android-build`), which need a GitHub sign-in and come zipped.

### Linux CLI

This installs the latest dev CLI into `~/.local/bin`, without a Rust toolchain:

```sh
d=$(mktemp -d) && curl -fsSL "https://github.com/ignaval/twr/releases/download/cli-dev/twr-$(uname -m)-unknown-linux-musl.tar.gz" | tar -xz -C "$d" twr && install -Dm755 "$d/twr" ~/.local/bin/twr && twr --version
```

These builds are unsigned: unlike a release's, their checksums carry no signature, so you trust GitHub's CI. Like the release's Linux builds, they leave out twr's own voices.

### Desktop app

On Arch (Omarchy included), with the `twr` CLI the app bundles:

```sh
f=$(mktemp -d)/twr-desktop-x86_64.pkg.tar.zst && curl -fL -o "$f" https://github.com/ignaval/twr/releases/download/desktop-dev/twr-desktop-x86_64.pkg.tar.zst && sudo pacman -U --noconfirm "$f" && install -Dm755 /opt/twr-desktop/resources/bin/twr ~/.local/bin/twr
```

On Debian or Ubuntu, `dpkg -i` installs it even when the version is the one already installed, which a dev build's usually is:

```sh
f=$(mktemp -d)/twr-desktop_amd64.deb && curl -fL -o "$f" https://github.com/ignaval/twr/releases/download/desktop-dev/twr-desktop_amd64.deb && sudo dpkg -i "$f"
```

On macOS, quit twr first. The disk image is ad hoc signed, not notarized: downloaded with a browser, macOS quarantines it and refuses to open the app. `curl` doesn't mark it, so this installs it and the CLI:

```sh
d=$(mktemp -d) && curl -fL -o "$d/twr.dmg" https://github.com/ignaval/twr/releases/download/desktop-dev/twr-arm64.dmg && hdiutil attach -nobrowse -mountpoint "$d/mnt" "$d/twr.dmg" && rm -rf /Applications/twr.app && ditto "$d/mnt/twr.app" /Applications/twr.app && hdiutil detach "$d/mnt" && mkdir -p ~/.local/bin && install -m755 /Applications/twr.app/Contents/Resources/bin/twr ~/.local/bin/twr
```

Each ad hoc signed build has a signature of its own, so macOS may ask again for what it granted the last one, such as the microphone.

### Android app

Open the link on the phone itself (no GitHub sign-in, no zip):

<https://github.com/ignaval/twr/releases/download/android-dev/twr-dev.apk>

- It is the debug APK, application id `tools.twr.mobile.dev`, installed beside the store app with its own hubs and data.
- `mobile.yml` builds it on each push to `dev` that changes `clients/`, the crates or the workflow, and publishes it only when the Android job passed and signed the APK with the shared debug key; a failed or stuck iOS job doesn't hold it back.
- Every dev build is signed with one key, the repository secret `ANDROID_DEBUG_KEYSTORE` ([mobile.md](mobile.md#local-development)), which is also the maintainer's Mac's own `~/.android/debug.keystore`. So each one installs over the last and keeps its pairing, and that Mac's local builds and CI's builds update each other.
- Android refuses an APK signed with another key over an installed one, with only "App not installed". A dev build installed before 2026-12-10 (each CI run then had a throwaway key) or built on another machine has to be uninstalled once first, which removes its data and pairing.
- A pull request's Mobile run keeps its APK as the `twr-android-build` artifact.

## From source

You need a stable Rust toolchain, 1.98 or newer, and git. The repository's `rust-toolchain.toml` pins the Rust that CI and the releases use (1.98.1). With rustup, cargo installs that version and uses it in the repository. To build with another toolchain, run `cargo +<toolchain> ...`.

```sh
cargo install --locked --git https://github.com/ignaval/twr twr-cli
```

builds the latest commit of the default branch, `dev`, where development happens. Add `--tag v0.2.0` (or another release tag) to build a release. (`--branch main` builds `main`, which can be ahead of the latest release with site and installer changes.) From a clone of the repository:

```sh
git clone https://github.com/ignaval/twr
cd twr
cargo install --locked --path crates/twr-cli
```

Either puts `twr` in `~/.cargo/bin`. `twr update` doesn't replace a `twr` installed by cargo: run the same `cargo install` again (add `--force` if cargo says it's already installed). SQLite is bundled, so there is no system library to install.

### A static Linux binary

The release builds are static musl binaries cross-compiled with [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild). With zig and cargo-zigbuild installed:

```sh
cargo zigbuild --release --locked -p twr-cli --target x86_64-unknown-linux-musl
# target/x86_64-unknown-linux-musl/release/twr
```

Without zig you can build a static glibc binary to copy to another Linux box:

```sh
RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --release -p twr-cli --target x86_64-unknown-linux-gnu
# target/x86_64-unknown-linux-gnu/release/twr
```

A static glibc build still loads glibc's name-service libraries at runtime when it resolves a host name, as a runner does when it reaches its hub by name. If that matters, build for `x86_64-unknown-linux-musl` with `cargo build`, which needs `musl-gcc` for the bundled SQLite.

## Shell completions

`twr completions <shell>` prints a completion script for twr's commands and options, for
`bash`, `zsh`, `fish`, `elvish` or `powershell`. It needs no hub. Write it where your shell
looks, then open a new shell:

```sh
# bash (with the bash-completion package)
mkdir -p ~/.local/share/bash-completion/completions
twr completions bash > ~/.local/share/bash-completion/completions/twr

# zsh: a directory on $fpath, before `compinit` in ~/.zshrc
mkdir -p ~/.zfunc
twr completions zsh > ~/.zfunc/_twr
# and in ~/.zshrc, once: fpath=(~/.zfunc $fpath); autoload -Uz compinit; compinit

# fish
mkdir -p ~/.config/fish/completions
twr completions fish > ~/.config/fish/completions/twr.fish
```

Run it again after `twr update` to pick up new commands.

## Where twr keeps things

| What | Default | With `TWR_HOME=X` |
|---|---|---|
| config | `~/.config/twr/config.toml` (`$XDG_CONFIG_HOME`) | `X/config.toml` |
| data: `twr.db`, `worktrees/`, `hub.log` | `~/.local/share/twr/` (`$XDG_DATA_HOME`) | `X/data/` |
| hub socket | `$XDG_RUNTIME_DIR/twr/hub.sock`, else `~/.local/state/twr/hub.sock` (`$XDG_STATE_HOME`) | `X/hub.sock` |
| data of [workspace](workspaces.md) `W` | `~/.local/share/twr/workspaces/W/` | `X/data/workspaces/W/` |
| hub socket of workspace `W` | `$XDG_RUNTIME_DIR/twr/ws/W.sock`, else `~/.local/state/twr/ws/W.sock` | `X/ws/W.sock` |

An empty variable counts as unset. `--socket` or `[hub] socket` in the config overrides the socket path. A Unix socket path can be at most 107 bytes on Linux and 103 on macOS.

To uninstall, delete the binary and, if you want the history gone too, the data directory. Thread worktrees live in the data directory, so commit what you want to keep first. Workspaces keep their data, worktrees included, inside it too (`workspaces/`). Their branches (`twr/<name>`, `twr/@<workspace>/<name>` in a named workspace, or under `twr/<home-path-hash>/` with `TWR_HOME`, with the name each thread had when its worktree was made) live in your repositories and stay.

## Next

```sh
twr                          # open the TUI (starts the hub in the background)
twr thread new <repo>        # start an agent thread on a git repository
```

See [usage.md](usage.md).
