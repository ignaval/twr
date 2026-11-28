//! An utterance's guard: `twr speech guard` ([`main`]), the parent of the program that says
//! it (`say`, `spd-say`, `[speech] command`), and the only process of twr's that signals
//! anything of it.
//!
//! A speaker ([`crate::engine`]) runs it for each program, as
//! `twr speech guard --control FD [--entry FD] [--cancel ARG]... -- PROGRAM [ARG]...`, in a
//! process group of its own, with:
//!
//! - its standard input, output and error the program's (the speaker's pipes: the text goes
//!   in, the program's error comes back); the guard hands them to the program and keeps
//!   `/dev/null` on its own;
//! - descriptor `--control FD`: one end of a Unix socket pair whose other end only the speaker
//!   has;
//! - with `--entry FD`: the utterance's entry in the speaker's tracking directory
//!   (`engine::live_dir`), locked (`flock`, exclusive) by the speaker as it made it, which
//!   holds [`NEW`] already. The guard alone holds that lock from then on, for as long as it
//!   lives: neither the program nor anything it starts gets the descriptor (nor the socket's).
//!
//! The speaker passes both by number, as they are in its own table (10 or more): nothing is
//! moved onto a fixed number as the guard starts, so nothing of the spawn's own (the pipe
//! that reports an `exec` error) can be overwritten.
//!
//! An entry is a log of records, one line each, only ever appended ([`record`]): `new` (the
//! speaker's, as it made it), `started`, `pgid <id>` if recorded, then `confirmed` or
//! `unconfirmed`. A write that fails midway leaves a line without its end. After a failed
//! group ID write the guard invalidates any fragment before starting the outcome on a fresh
//! line. The last complete status line determines the outcome ([`last_record`]).
//!
//! What it does:
//!
//! 1. With an entry, it records `started` in it, whole, before anything starts: when it can't
//!    (the disk full, a file size limit), the program is not started: `unrecorded <errno>`
//!    on the socket, `confirmed` (nothing runs, and the entry still says `new`), exit 125.
//!    Before each attempt to start the program, it checks the control socket for a stop or
//!    the speaker's disappearance. A stop there skips the program and its cancel, reporting
//!    `failed <ECANCELED>` and `confirmed`. Otherwise it starts the program in its own process
//!    group (its id the program's pid), outside the guard's. A program it can't start:
//!    `failed <errno>` on the socket, `confirmed` (nothing runs), exit 127.
//! 2. It waits for the first of: the program's end, a line on the socket (the speaker's
//!    `stop`), the socket's end without one (the speaker is gone, however it ended: SIGKILL
//!    too).
//! 3. Stopped (the line or the end): it kills the program's group (SIGKILL) and waits (at most
//!    [`LEADER_WAIT`], killing again) until the program exits.
//! 4. Once the program exited, and before it is reaped, its group is killed whole (what it
//!    left there: a player in the background) while its pid, a zombie's, still holds the
//!    group's id. Once the leader is reaped, the group is only checked (`kill` with signal 0,
//!    which delivers nothing), since the id could then be reused. The check waits up to
//!    [`GROUP_WAIT`] for the group to empty.
//! 5. If the utterance stopped or did not finish cleanly, the cancel (`--cancel`: `spd-say -C`)
//!    runs next (at most [`CANCEL_WAIT`], in a group of its own handled the same way).
//!    Speech-dispatcher can still play text after its client fails. If the program group
//!    is gone, it cannot submit any more text after the cancel. A failed or timed-out
//!    cancel leaves the utterance unconfirmed.
//! 6. The guard records `confirmed` if it saw the group empty and any cancel succeeded.
//!    Otherwise it records `unconfirmed`. It writes the outcome to the entry and then sends
//!    `exited <wait status>` and outcome on the socket. The guard exits with the program's
//!    status, releasing the lock.
//!
//! A process that left the program's group (`setsid`, a daemon such as speech-dispatcher) is
//! not tracked: for a daemon, the cancel is what silences it. The guard ignores SIGTERM,
//! SIGINT, SIGHUP, SIGQUIT, SIGPIPE and SIGXFSZ (the program gets them back at their default),
//! so a speaker's group or terminal asked to stop leaves it to finish, and a write past a file
//! size limit fails instead of killing it. It sets SIGCHLD to its default whatever it
//! inherited (ignored, the system would reap its children for it, and their ids could be
//! another's as it signals them).
//!
//! Every signal it sends goes through [`Unreaped::kill_group`]: to the group of a child of its
//! own that it has not reaped yet (and that the system says is still its own to wait for),
//! whose id no other process can take while that child, alive or a zombie, holds its pid. No
//! pid of another process is ever signalled.

use std::ffi::OsString;
use std::io::Write;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

/// The record a speaker makes its entry with, before any guard has it: nothing started.
pub const NEW: &str = "new\n";

/// The record the guard makes before it starts the program.
pub const STARTED: &str = "started\n";

/// An entry's or the socket's outcome when the group was seen empty and any cancel succeeded.
pub const CONFIRMED: &str = "confirmed\n";

/// An entry's or the socket's outcome when the group was not seen empty or cancel failed.
pub const UNCONFIRMED: &str = "unconfirmed\n";

/// What an entry's records (`text`, all of it) say: the last whole status line
/// (`new`, `started`, `confirmed`, `unconfirmed`); none when it has no whole line. A line
/// without its end (a write that failed midway) counts for nothing.
pub fn last_record(text: &str) -> Option<&str> {
    let whole = &text[..text.rfind('\n')?];
    let mut lines = whole.rsplit('\n');
    let last = lines.next()?;
    if last.starts_with("pgid ") {
        lines.next()
    } else {
        Some(last)
    }
}

/// A positive group id from a complete tracking record.
pub(crate) fn recorded_pgid(text: &str) -> Option<libc::pid_t> {
    let whole = &text[..text.rfind('\n')?];
    whole
        .lines()
        .find_map(|line| line.strip_prefix("pgid "))
        .and_then(|pid| pid.parse().ok())
        .filter(|&pid| pid > 1)
}

/// How long a stopped program (or a cancel past its time) is waited for once killed.
pub const LEADER_WAIT: Duration = Duration::from_secs(1);

/// How long a group is waited for until it is empty once its leader was reaped.
pub const GROUP_WAIT: Duration = Duration::from_secs(5);

/// How long the cancel may take.
pub const CANCEL_WAIT: Duration = Duration::from_secs(1);

/// Set (to anything) in the environment of a guard run by a test binary ([`test_entry`]);
/// never passed on to a program.
pub const TEST_ENV: &str = "TWR_SPEECH_GUARD_TEST";

/// The signals the guard ignores (and its children get back at their default).
const IGNORED: [libc::c_int; 6] = [
    libc::SIGTERM,
    libc::SIGINT,
    libc::SIGHUP,
    libc::SIGQUIT,
    libc::SIGPIPE,
    libc::SIGXFSZ,
];

/// What the guard was asked to run.
#[derive(Debug, PartialEq)]
struct Args {
    control: RawFd,
    entry: Option<RawFd>,
    cancel: Vec<OsString>,
    program: OsString,
    args: Vec<OsString>,
}

fn parse(args: Vec<OsString>) -> Result<Args, String> {
    let mut it = args.into_iter();
    let (mut control, mut entry, mut cancel) = (None, None, Vec::new());
    let fd = |flag: &str, v: Option<OsString>| -> Result<RawFd, String> {
        let v = v.ok_or(format!("{flag} needs a descriptor"))?;
        match v.to_str().and_then(|s| s.parse::<RawFd>().ok()) {
            // Never a standard one: those are the program's.
            Some(n) if n > 2 => Ok(n),
            _ => Err(format!(
                "{flag} {v:?}: not a descriptor past the standard ones"
            )),
        }
    };
    loop {
        match it.next() {
            Some(a) if a == "--control" => control = Some(fd("--control", it.next())?),
            Some(a) if a == "--entry" => entry = Some(fd("--entry", it.next())?),
            Some(a) if a == "--cancel" => {
                cancel.push(it.next().ok_or("--cancel needs an argument")?);
            }
            Some(a) if a == "--" => break,
            Some(a) => return Err(format!("unexpected argument {a:?}")),
            None => return Err("no program: `-- PROGRAM [ARG]...`".into()),
        }
    }
    let control = control.ok_or("no --control descriptor")?;
    if entry == Some(control) {
        return Err("--control and --entry name the same descriptor".into());
    }
    let program = it.next().ok_or("no program: `-- PROGRAM [ARG]...`")?;
    Ok(Args {
        control,
        entry,
        cancel,
        program,
        args: it.collect(),
    })
}

/// Runs the guard (see the module docs) with `args`, those after `twr speech guard`. Never
/// returns. Misused (arguments, descriptors a speaker did not set up): a line on stderr, exit
/// 125, nothing run.
pub fn main(args: Vec<OsString>) -> ! {
    let fail = |e: String| -> ! {
        eprintln!("twr speech guard: {e} (it is run by a speaker, for one of its programs)");
        std::process::exit(125)
    };
    let args = parse(args).unwrap_or_else(|e| fail(e));
    for fd in [Some(args.control), args.entry].into_iter().flatten() {
        // SAFETY: only sets a flag of a descriptor of this process.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
            fail(format!(
                "descriptor {fd}: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    // SAFETY: sets this process's dispositions of signals that have no handler of ours.
    unsafe {
        for s in IGNORED {
            libc::signal(s, libc::SIG_IGN);
        }
        // Ignored, its children would be reaped by the system as they exit: their ids (and
        // their groups') free for another process while the guard still takes them as its own.
        libc::signal(libc::SIGCHLD, libc::SIG_DFL);
    }
    run(args)
}

/// [`main`] for a test binary standing in for `twr` ([`crate::engine::test_guard`]): with
/// [`TEST_ENV`] set, runs the guard with the arguments after the first `--` (libtest's);
/// without it, returns at once.
pub fn test_entry() {
    if std::env::var_os(TEST_ENV).is_some() {
        main(
            std::env::args_os()
                .skip_while(|a| a != "--")
                .skip(1)
                .collect(),
        );
    }
}

fn run(a: Args) -> ! {
    let ctl = a.control;
    if let Some(entry) = a.entry {
        if let Err(e) = record(entry, STARTED) {
            // Not started: the entry still says `new` (a line cut short counts for nothing).
            tell(
                ctl,
                &format!("unrecorded {}\n", e.raw_os_error().unwrap_or(0)),
            );
            tell(ctl, CONFIRMED);
            std::process::exit(125)
        }
    }
    let mut cmd = Command::new(&a.program);
    cmd.args(&a.args);
    let mut program = match Unreaped::spawn(&mut cmd, Some(ctl)) {
        Ok(p) => p,
        Err(e) => {
            tell(ctl, &format!("failed {}\n", e.raw_os_error().unwrap_or(0)));
            if let Some(entry) = a.entry {
                // Not recorded: it says `started`, not confirmed (nothing ran, though).
                let _ = record(entry, CONFIRMED);
            }
            tell(ctl, CONFIRMED);
            std::process::exit(127)
        }
    };
    let pgid = format!("pgid {}\n", program.pid);
    let pgid_in_entry = a.entry.is_none_or(|entry| record(entry, &pgid).is_ok());
    if !a.cancel.is_empty() {
        tell(ctl, &pgid);
    }
    // The program has its standard descriptors: none is held open by the guard from now on
    // (its stdin's writer sees it end with the program, its stderr's reader too).
    quiet_stdio();
    let stopped = program.wait_or_stop(ctl);
    let mut confirmed = true;
    if stopped && program.state == Exit::Running {
        program.kill_group();
        program.wait_exit(LEADER_WAIT, true);
    }
    let mut status = None;
    match program.state {
        Exit::Exited => {
            // A zombie now: its pid still holds the group's id. What it left there goes.
            program.kill_group();
            std::thread::sleep(Duration::from_millis(1));
            program.kill_group();
            let pgid = program.pid;
            match program.reap() {
                Some(raw) => status = Some(raw),
                // How it ended is not known: not said, and not confirmed.
                None => confirmed = false,
            }
            if !group_gone(pgid, GROUP_WAIT) {
                confirmed = false;
            }
        }
        // It did not exit (it can't be killed), or whether it did can't be known.
        Exit::Running | Exit::Lost => confirmed = false,
    }
    if !a.cancel.is_empty() && (stopped || status != Some(0) || !confirmed) {
        confirmed &= cancel(&a.cancel);
    }
    let outcome = if confirmed { CONFIRMED } else { UNCONFIRMED };
    if let Some(entry) = a.entry {
        // If this fails, the entry stays unconfirmed.
        let _ = record_outcome(entry, outcome, pgid_in_entry);
    }
    // The speaker may advance as soon as it sees the exit.
    if let Some(raw) = status {
        tell(ctl, &format!("exited {raw}\n"));
    }
    tell(ctl, outcome);
    exit_like(status)
}

/// What is known of an [`Unreaped`] child's end.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Exit {
    /// Not seen to exit.
    Running,
    /// Exited (a zombie, not reaped yet).
    Exited,
    /// Waiting for it failed: whether it exited is not known (nor, then, whether its id is
    /// still its own), so it is never signalled again.
    Lost,
}

/// A child of the guard, in a process group of its own, not reaped yet: its pid, and the id
/// of the group it leads, are its own until [`Unreaped::reap`] (no process takes a group's id
/// over while the pid that made it is held, alive or a zombie).
struct Unreaped {
    pid: libc::pid_t,
    /// A byte on it once its watcher's wait ended (`waitid` with `WNOWAIT`, which leaves it
    /// unreaped): `x` it exited, anything else (or its end) the wait failed.
    exits: UnixStream,
    state: Exit,
}

impl Unreaped {
    /// Starts `cmd` as the leader of a new process group, its signals at their default and
    /// [`TEST_ENV`] out of its environment. Its watcher (a thread) is made first: one that
    /// can't be is an error before anything runs. "Text file busy" (ETXTBSY: a program written
    /// just now, whose write descriptor a process forked meanwhile holds until its own exec)
    /// passes in a moment: tried again a few times. With `ctl`, a pending stop or EOF
    /// cancels the attempt before it starts a child.
    fn spawn(cmd: &mut Command, ctl: Option<RawFd>) -> std::io::Result<Unreaped> {
        cmd.process_group(0).env_remove(TEST_ENV);
        // SAFETY: `signal` is async-signal-safe and touches only the child's dispositions.
        unsafe {
            cmd.pre_exec(|| {
                for s in IGNORED {
                    libc::signal(s, libc::SIG_DFL);
                }
                Ok(())
            });
        }
        let (exits, tell_exit) = UnixStream::pair()?;
        let (pid_tx, pid_rx) = std::sync::mpsc::channel::<libc::pid_t>();
        std::thread::Builder::new().spawn(move || {
            // No child: nothing started.
            let Ok(pid) = pid_rx.recv() else { return };
            let said = loop {
                // SAFETY: a zeroed siginfo_t is a valid out-parameter; `WNOWAIT` leaves the
                // child as it is (a zombie, once it exited).
                let r = unsafe {
                    let mut info: libc::siginfo_t = std::mem::zeroed();
                    libc::waitid(
                        libc::P_PID,
                        pid as libc::id_t,
                        &mut info,
                        libc::WEXITED | libc::WNOWAIT,
                    )
                };
                if r == 0 {
                    break b"x";
                }
                if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    break b"?";
                }
            };
            let _ = (&tell_exit).write_all(said);
        })?;
        let mut tries = 0;
        let child = loop {
            if ctl.is_some_and(stop_requested) {
                return Err(std::io::Error::from_raw_os_error(libc::ECANCELED));
            }
            match cmd.spawn() {
                Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 5 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(20 * tries));
                }
                r => break r?,
            }
        };
        let pid = child.id() as libc::pid_t;
        // Dropping a `std::process::Child` neither waits for it nor signals it.
        drop(child);
        let mut it = Unreaped {
            pid,
            exits,
            state: Exit::Running,
        };
        if pid_tx.send(pid).is_err() {
            // Its watcher is gone (it can't be, short of a panic): not left running unwatched.
            it.kill_group();
            it.reap();
            return Err(std::io::Error::other("its watcher ended"));
        }
        Ok(it)
    }

    /// Whether it is still this process's to wait for (running, or a zombie not reaped), as
    /// the system says now, without waiting. Only this process can change that (by reaping
    /// it: SIGCHLD is at its default), so it holds until [`Unreaped::reap`].
    fn ours(&self) -> bool {
        loop {
            // SAFETY: a zeroed siginfo_t is a valid out-parameter; `WNOWAIT | WNOHANG` neither
            // reaps nor waits.
            let r = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                libc::waitid(
                    libc::P_PID,
                    self.pid as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
                )
            };
            if r == 0 {
                return true;
            }
            if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                return false;
            }
        }
    }

    /// Kills its process group whole (SIGKILL). The only signal the guard sends; never once
    /// whether it is still its own is not known ([`Exit::Lost`], [`Unreaped::ours`]).
    fn kill_group(&mut self) {
        if self.state == Exit::Lost {
            return;
        }
        if !self.ours() {
            self.state = Exit::Lost;
            return;
        }
        // SAFETY: a negative pid names the group of a child of ours not reaped yet (`reap`
        // consumes `self`, and nothing else reaps it), whose id is still its own.
        unsafe {
            libc::kill(-self.pid, libc::SIGKILL);
        }
    }

    /// Reads what its watcher said, waiting at most `limit` (none: as long as it takes);
    /// whether it said (its state is no longer [`Exit::Running`]).
    fn watch(&mut self, limit: Option<Duration>) -> bool {
        if self.state != Exit::Running {
            return true;
        }
        if !readable(&[self.exits.as_raw_fd()], limit)[0] {
            return false;
        }
        let mut b = [0u8; 1];
        self.state = match std::io::Read::read(&mut &self.exits, &mut b) {
            Ok(1) if b[0] == b'x' => Exit::Exited,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => return false,
            _ => Exit::Lost,
        };
        true
    }

    /// Waits at most `limit` until it exited (not reaping it), or waiting for it failed,
    /// killing its group again every 50 ms with `rekill`; whether either came.
    fn wait_exit(&mut self, limit: Duration, rekill: bool) -> bool {
        let until = Instant::now() + limit;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let step = if rekill {
                left.min(Duration::from_millis(50))
            } else {
                left
            };
            if self.watch(Some(step)) {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            if rekill {
                self.kill_group();
            }
        }
    }

    /// Waits until it exits (or waiting for it fails) or the speaker says stop on `ctl` (a
    /// line, or its end): whether the speaker did first.
    fn wait_or_stop(&mut self, ctl: RawFd) -> bool {
        loop {
            let ready = readable(&[self.exits.as_raw_fd(), ctl], None);
            if ready[0] && self.watch(Some(Duration::ZERO)) {
                return false;
            }
            if ready[1] && stop_requested(ctl) {
                return true;
            }
        }
    }

    /// Reaps it (once it exited): its wait status; none when waiting for it failed (then how
    /// it ended is not known). Its pid, and its group's id, may be another process's from now
    /// on.
    fn reap(self) -> Option<i32> {
        let mut status = 0;
        loop {
            // SAFETY: waits for a child of ours.
            let r = unsafe { libc::waitpid(self.pid, &mut status, 0) };
            if r == self.pid {
                return Some(status);
            }
            if r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return None;
        }
    }
}

/// Checks for a stop without waiting. The speaker only sends `stop\n`, so a partial write
/// also counts. EOF means the speaker is gone, and a broken control socket stops playback.
fn stop_requested(ctl: RawFd) -> bool {
    let mut buf = [0u8; 64];
    loop {
        // SAFETY: reads into a buffer of ours. MSG_DONTWAIT applies to this read only.
        let n = unsafe { libc::recv(ctl, buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) };
        if n >= 0 {
            return true;
        }
        match std::io::Error::last_os_error().kind() {
            std::io::ErrorKind::Interrupted => continue,
            std::io::ErrorKind::WouldBlock => return false,
            _ => return true,
        }
    }
}

/// Which of `fds` are readable (or at their end, or failed), waiting at most `limit` (none:
/// as long as it takes) for one to be.
fn readable(fds: &[RawFd], limit: Option<Duration>) -> Vec<bool> {
    let mut polled: Vec<libc::pollfd> = fds
        .iter()
        .map(|&fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    let timeout = match limit {
        None => -1,
        // Rounded up: a wait of a fraction of a millisecond is no spin.
        Some(d) => d.as_micros().div_ceil(1000).min(i32::MAX as u128) as libc::c_int,
    };
    // SAFETY: an array of pollfd of the length given.
    let n = unsafe { libc::poll(polled.as_mut_ptr(), polled.len() as libc::nfds_t, timeout) };
    if n <= 0 {
        return vec![false; fds.len()];
    }
    polled.iter().map(|p| p.revents != 0).collect()
}

/// Whether process group `pgid` is empty, checked (signal 0 delivers nothing) until it is, at
/// most `limit`. A member that can't be signalled (EPERM) counts as there.
pub(crate) fn group_gone(pgid: libc::pid_t, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    let mut step = Duration::from_millis(1);
    loop {
        // SAFETY: signal 0 only checks whether the group has a process.
        let r = unsafe { libc::kill(-pgid, 0) };
        if r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(step);
        step = (step * 2).min(Duration::from_millis(20));
    }
}

/// Runs the cancel (`argv`), its standard descriptors the guard's `/dev/null`, at most
/// [`CANCEL_WAIT`]; killed (its group) past that, and what it left in its group killed as it
/// ends.
fn cancel(argv: &[OsString]) -> bool {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    let Ok(mut c) = Unreaped::spawn(&mut cmd, None) else {
        return false;
    };
    let in_time = c.wait_exit(CANCEL_WAIT, false);
    if !in_time {
        c.kill_group();
        c.wait_exit(LEADER_WAIT, true);
    }
    if c.state != Exit::Exited {
        return false;
    }
    c.kill_group();
    let status = c.reap();
    in_time && status == Some(0)
}

/// Puts `/dev/null` on the guard's standard descriptors.
fn quiet_stdio() {
    // SAFETY: opens and duplicates descriptors of this process only.
    unsafe {
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        if null < 0 {
            return;
        }
        for fd in 0..=2 {
            libc::dup2(null, fd);
        }
        if null > 2 {
            libc::close(null);
        }
    }
}

/// Says `line` on the control socket `ctl` (nothing when the speaker is gone).
fn tell(ctl: RawFd, line: &str) {
    // SAFETY: writes a buffer of ours; SIGPIPE is ignored.
    unsafe {
        libc::write(ctl, line.as_ptr().cast(), line.len());
    }
}

/// After a failed group ID write, put the outcome on a fresh line. A space
/// invalidates any digits left in the partial group ID before terminating it.
fn record_outcome(fd: RawFd, outcome: &str, pgid_in_entry: bool) -> std::io::Result<()> {
    if pgid_in_entry {
        record(fd, outcome)
    } else {
        record(fd, &format!(" \n{outcome}"))
    }
}

/// Appends `what` to the entry `fd`, returning `Ok` once it is there whole. A
/// write that fails midway may leave an incomplete line, which counts for nothing
/// ([`last_record`]).
fn record(fd: RawFd, what: &str) -> std::io::Result<()> {
    let err = std::io::Error::last_os_error;
    // SAFETY: reads and sets the status flags of a descriptor of ours.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags == -1 {
            return Err(err());
        }
        if flags & libc::O_APPEND == 0
            && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_APPEND) == -1
        {
            return Err(err());
        }
    }
    let mut left = what.as_bytes();
    while !left.is_empty() {
        // SAFETY: writes a buffer of ours (SIGXFSZ is ignored: past a size limit, an error).
        let n = unsafe { libc::write(fd, left.as_ptr().cast(), left.len()) };
        match n {
            -1 if err().raw_os_error() == Some(libc::EINTR) => {}
            -1 => return Err(err()),
            0 => return Err(std::io::ErrorKind::WriteZero.into()),
            n => left = &left[n as usize..],
        }
    }
    Ok(())
}

/// Exits as the program did, of its wait status `raw` (its code, or its signal, raised on the
/// guard itself without a core dump); 137 when it was not reaped.
fn exit_like(raw: Option<i32>) -> ! {
    let Some(raw) = raw else {
        std::process::exit(128 + libc::SIGKILL)
    };
    if libc::WIFEXITED(raw) {
        std::process::exit(libc::WEXITSTATUS(raw));
    }
    let sig = libc::WTERMSIG(raw);
    // SAFETY: resets this process's core limit and the signal's disposition and mask, then
    // raises it on this process only.
    unsafe {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &none);
        libc::signal(sig, libc::SIG_DFL);
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, sig);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
        libc::raise(sig);
    }
    std::process::exit(128 + sig)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_queued_during_spawn_is_handled_afterward() {
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("5");
        let (speaker, guard) = UnixStream::pair().unwrap();
        let from = speaker.as_raw_fd();
        let ctl = guard.as_raw_fd();
        // Queue the stop after the guard's check and before spawn returns.
        // SAFETY: the child only writes a fixed message to its inherited socket.
        unsafe {
            cmd.pre_exec(move || {
                let stop = b"stop\n";
                if libc::write(from, stop.as_ptr().cast(), stop.len()) == stop.len() as isize {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }
        let mut child = {
            let _spawning = crate::test_support::spawn_lock();
            Unreaped::spawn(&mut cmd, Some(ctl)).unwrap()
        };
        let stopped = child.wait_or_stop(ctl);
        child.kill_group();
        child.wait_exit(LEADER_WAIT, true);
        let raw = child.reap();
        assert!(stopped, "the stop sent during launch was missed");
        assert_eq!(raw, Some(libc::SIGKILL));
    }

    #[test]
    fn its_arguments_are_parsed_or_refused() {
        let a = |s: &[&str]| parse(s.iter().map(OsString::from).collect());
        assert_eq!(
            a(&[
                "--control",
                "11",
                "--entry",
                "12",
                "--cancel",
                "spd-say",
                "--cancel",
                "-C",
                "--",
                "p",
                "-x",
                "--"
            ]),
            Ok(Args {
                control: 11,
                entry: Some(12),
                cancel: vec!["spd-say".into(), "-C".into()],
                program: "p".into(),
                args: vec!["-x".into(), "--".into()],
            })
        );
        assert_eq!(a(&["--control", "10", "--", "p"]).unwrap().entry, None);
        assert!(a(&["--control", "10", "--"]).is_err());
        assert!(a(&["--control", "10", "p"]).is_err());
        assert!(a(&["--control", "10", "--cancel"]).is_err());
        assert!(a(&["--", "p"]).is_err(), "no control");
        for bad in ["2", "0", "-1", "x", ""] {
            assert!(a(&["--control", bad, "--", "p"]).is_err(), "{bad}");
            assert!(
                a(&["--control", "10", "--entry", bad, "--", "p"]).is_err(),
                "{bad}"
            );
        }
        assert!(a(&["--control", "10", "--entry", "10", "--", "p"]).is_err());
    }

    /// What an entry says is its last whole record: a line cut short counts for nothing.
    #[test]
    fn an_entry_says_its_last_whole_record() {
        assert_eq!(last_record(""), None);
        assert_eq!(last_record("ne"), None);
        assert_eq!(last_record(NEW), Some("new"));
        assert_eq!(last_record("new\nsta"), Some("new"));
        assert_eq!(last_record("new\nstarted\n"), Some("started"));
        assert_eq!(last_record("new\nstarted\nconf"), Some("started"));
        assert_eq!(last_record("new\nstarted\nconfirmed\n"), Some("confirmed"));
        assert_eq!(last_record("\n"), Some(""));
        assert_eq!(last_record("new\nstarted\npgid 42\n"), Some("started"));
        assert_eq!(
            recorded_pgid("new\nstarted\npgid 42\nunconfirmed\n"),
            Some(42)
        );
        assert_eq!(recorded_pgid("new\nstarted\npgid 42"), None);
        assert_eq!(recorded_pgid("new\nstarted\npgid -42\n"), None);
    }

    #[test]
    fn an_outcome_survives_a_torn_pgid_without_authorizing_recovery_of_the_fragment() {
        for (fragment, outcome) in [("pgid 42", UNCONFIRMED), ("pgi", CONFIRMED)] {
            let mut file = tempfile::tempfile().unwrap();
            write!(file, "{NEW}{STARTED}{fragment}").unwrap();
            record_outcome(file.as_raw_fd(), outcome, false).unwrap();
            use std::io::{Read, Seek};
            file.rewind().unwrap();
            let mut log = String::new();
            file.read_to_string(&mut log).unwrap();
            assert_eq!(last_record(&log), Some(outcome.trim_end()));
            assert_eq!(recorded_pgid(&log), None);
        }
    }

    /// Every signal of the guard's goes through [`Unreaped::kill_group`] (a group whose leader
    /// is an unreaped child of its own); the only other `kill` checks (signal 0). Nothing of
    /// the speaker's ([`crate::engine`]) signals a process at all, nor moves a descriptor onto
    /// a fixed number as a guard starts (it could be one the spawn itself uses).
    #[test]
    fn only_the_guard_signals_and_only_its_unreaped_childrens_groups() {
        let code = |src: &'static str| src.split("#[cfg(test)]\nmod tests").next().unwrap();
        let guard = code(include_str!("guard.rs"));
        let kills: Vec<&str> = guard
            .match_indices("libc::kill(")
            .map(|(i, _)| guard[i..].lines().next().unwrap())
            .collect();
        assert_eq!(
            kills,
            [
                "libc::kill(-self.pid, libc::SIGKILL);",
                "libc::kill(-pgid, 0) };"
            ],
            "{kills:?}"
        );
        assert_eq!(
            guard.matches("libc::raise(").count(),
            1,
            "itself, as it exits"
        );
        let engine = code(include_str!("engine.rs"));
        for signal in [
            "libc::kill(",
            "killpg(",
            "start_kill(",
            ".kill()",
            "kill_on_drop(true)",
            "libc::raise(",
            "dup2(",
        ] {
            assert!(!engine.contains(signal), "the speaker does it: {signal}");
        }
    }
}
