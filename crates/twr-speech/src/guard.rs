//! An utterance's guard: `twr speech guard` ([`main`]), the parent of the program that says
//! it (`say`, `spd-say`, `[speech] command`), and the only process of twr's that signals
//! anything of it.
//!
//! A speaker ([`crate::engine`]) runs it for each program, as
//! `twr speech guard [--entry] [--cancel ARG]... -- PROGRAM [ARG]...`, in a process group of
//! its own, with:
//!
//! - its standard input, output and error the program's (the speaker's pipes: the text goes
//!   in, the program's error comes back); the guard hands them to the program and keeps
//!   `/dev/null` on its own;
//! - descriptor [`CONTROL_FD`]: one end of a Unix socket pair whose other end only the speaker
//!   has;
//! - with `--entry`, descriptor [`ENTRY_FD`]: the utterance's entry in the speaker's tracking
//!   directory (`engine::live_dir`), locked (`flock`, exclusive) by the speaker as it made
//!   it. The guard alone holds that lock from then on, for as long as it lives: neither the
//!   program nor anything it starts gets the descriptor (nor the socket's).
//!
//! What it does:
//!
//! 1. With an entry, it writes `started` in it, then starts the program in a new process group
//!    of the program's own (its id the program's pid), outside the guard's. A program it can't
//!    start: `failed <errno>` on the socket, `confirmed` (nothing runs), exit 127.
//! 2. It waits for the first of: the program's end, a line on the socket (the speaker's
//!    `stop`), the socket's end without one (the speaker is gone, however it ended: SIGKILL
//!    too).
//! 3. Stopped (the line or the end): it kills the program's group (SIGKILL) and waits (at most
//!    [`LEADER_WAIT`], killing again) until the program exits.
//! 4. Once the program exited, and before it is reaped, its group is killed whole (what it
//!    left there: a player in the background) while its pid, a zombie's, still holds the
//!    group's id. Then it is reaped and `exited <wait status>` said on the socket. From then
//!    on the group is only checked (`kill` with signal 0, which delivers nothing), never
//!    signalled: once the leader is reaped nothing proves the id is still that group's. It is
//!    waited for (at most [`GROUP_WAIT`]) until it is empty.
//! 5. Stopped, with a cancel (`--cancel`: `spd-say -C`), that runs next (at most
//!    [`CANCEL_WAIT`], in a group of its own handled the same way): speech-dispatcher, not
//!    `spd-say`, plays the text, and the program is gone by then, so it can't hand anything on
//!    after it. Its result is not the guard's to judge (the speaker and `twr speech silence`
//!    run their own and say how it went).
//! 6. Its outcome: `confirmed` when the program's group was seen empty, `unconfirmed`
//!    otherwise (the program did not exit, or something stayed in its group: a process that
//!    can't be killed, a zombie its parent does not reap). Written in the entry first, then
//!    said on the socket; then the guard exits as the program did (its exit code, or the
//!    signal that ended it), releasing the lock.
//!
//! A process that left the program's group (`setsid`, a daemon such as speech-dispatcher) is
//! not tracked: for a daemon, the cancel is what silences it. The guard ignores SIGTERM,
//! SIGINT, SIGHUP, SIGQUIT and SIGPIPE (the program gets them back at their default), so a
//! speaker's group or terminal asked to stop leaves it to finish.
//!
//! Every signal it sends goes through [`Unreaped::kill_group`]: to the group of a child of its
//! own that it has not reaped yet, whose id no other process can take while that child, alive
//! or a zombie, holds its pid. No pid of another process is ever signalled.

use std::ffi::OsString;
use std::io::Write;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

/// The guard's end of its control socket.
pub const CONTROL_FD: RawFd = 3;

/// The utterance's entry, locked, with `--entry`.
pub const ENTRY_FD: RawFd = 4;

/// What an entry holds once the guard started the program (and until it says its outcome).
pub const STARTED: &str = "started\n";

/// An entry's outcome, or the socket's: the program's group was seen empty.
pub const CONFIRMED: &str = "confirmed\n";

/// An entry's outcome, or the socket's: the program's group was not seen empty.
pub const UNCONFIRMED: &str = "unconfirmed\n";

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
const IGNORED: [libc::c_int; 5] = [
    libc::SIGTERM,
    libc::SIGINT,
    libc::SIGHUP,
    libc::SIGQUIT,
    libc::SIGPIPE,
];

/// What the guard was asked to run.
#[derive(Debug, PartialEq)]
struct Args {
    entry: bool,
    cancel: Vec<OsString>,
    program: OsString,
    args: Vec<OsString>,
}

fn parse(args: Vec<OsString>) -> Result<Args, String> {
    let mut it = args.into_iter();
    let (mut entry, mut cancel) = (false, Vec::new());
    loop {
        match it.next() {
            Some(a) if a == "--entry" => entry = true,
            Some(a) if a == "--cancel" => {
                cancel.push(it.next().ok_or("--cancel needs an argument")?);
            }
            Some(a) if a == "--" => break,
            Some(a) => return Err(format!("unexpected argument {a:?}")),
            None => return Err("no program: `-- PROGRAM [ARG]...`".into()),
        }
    }
    let program = it.next().ok_or("no program: `-- PROGRAM [ARG]...`")?;
    Ok(Args {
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
    let fds = [Some(CONTROL_FD), args.entry.then_some(ENTRY_FD)];
    for fd in fds.into_iter().flatten() {
        // SAFETY: only sets a flag of a descriptor of this process.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
            fail(format!(
                "descriptor {fd}: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    for s in IGNORED {
        // SAFETY: sets this process's disposition of a signal that has no handler of ours.
        unsafe {
            libc::signal(s, libc::SIG_IGN);
        }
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
    if a.entry {
        record(STARTED);
    }
    let mut cmd = Command::new(&a.program);
    cmd.args(&a.args);
    let mut program = match Unreaped::spawn(&mut cmd) {
        Ok(p) => p,
        Err(e) => {
            tell(&format!("failed {}\n", e.raw_os_error().unwrap_or(0)));
            if a.entry {
                record(CONFIRMED);
            }
            tell(CONFIRMED);
            std::process::exit(127)
        }
    };
    // The program has its standard descriptors: none is held open by the guard from now on
    // (its stdin's writer sees it end with the program, its stderr's reader too).
    quiet_stdio();
    let stopped = program.wait_or_stop();
    let mut confirmed = true;
    if stopped {
        program.kill_group();
        if !program.wait_exit(LEADER_WAIT, true) {
            confirmed = false;
        }
    }
    let mut status = None;
    if program.exited() {
        // A zombie now: its pid still holds the group's id. What it left there goes.
        program.kill_group();
        std::thread::sleep(Duration::from_millis(1));
        program.kill_group();
        let pgid = program.pid;
        let raw = program.reap();
        tell(&format!("exited {raw}\n"));
        if !group_gone(pgid, GROUP_WAIT) {
            confirmed = false;
        }
        status = Some(raw);
    }
    if stopped && !a.cancel.is_empty() {
        cancel(&a.cancel);
    }
    let outcome = if confirmed { CONFIRMED } else { UNCONFIRMED };
    if a.entry {
        record(outcome);
    }
    tell(outcome);
    exit_like(status)
}

/// A child of the guard, in a process group of its own, not reaped yet: its pid, and the id
/// of the group it leads, are its own until [`Unreaped::reap`] (no process takes a group's id
/// over while the pid that made it is held, alive or a zombie).
struct Unreaped {
    pid: libc::pid_t,
    /// Readable once it exited (a thread waits for that without reaping it: `WNOWAIT`).
    exits: UnixStream,
    exited: bool,
}

impl Unreaped {
    /// Starts `cmd` as the leader of a new process group, its signals at their default and
    /// [`TEST_ENV`] out of its environment. "Text file busy" (ETXTBSY: a program written just
    /// now, whose write descriptor a process forked meanwhile holds until its own exec) passes
    /// in a moment: tried again a few times.
    fn spawn(cmd: &mut Command) -> std::io::Result<Unreaped> {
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
        let mut tries = 0;
        let child = loop {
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
        std::thread::spawn(move || {
            loop {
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
                if r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    break;
                }
            }
            let _ = (&tell_exit).write_all(b"x");
        });
        Ok(Unreaped {
            pid,
            exits,
            exited: false,
        })
    }

    /// Kills its process group whole (SIGKILL). The only signal the guard sends.
    fn kill_group(&self) {
        // SAFETY: a negative pid names the group of a child of ours not reaped yet (`reap`
        // consumes `self`), whose id is still its own.
        unsafe {
            libc::kill(-self.pid, libc::SIGKILL);
        }
    }

    /// Whether it exited, without waiting.
    fn exited(&mut self) -> bool {
        self.wait_exit(Duration::ZERO, false)
    }

    /// Waits at most `limit` until it exited (not reaping it), killing its group again every
    /// 50 ms with `rekill`; whether it did.
    fn wait_exit(&mut self, limit: Duration, rekill: bool) -> bool {
        let until = Instant::now() + limit;
        loop {
            if self.exited {
                return true;
            }
            let left = until.saturating_duration_since(Instant::now());
            let step = if rekill {
                left.min(Duration::from_millis(50))
            } else {
                left
            };
            if readable(&[self.exits.as_raw_fd()], Some(step))[0] {
                self.exited = true;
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

    /// Waits until it exits or the speaker says stop (a line on the socket, or its end):
    /// whether the speaker did first.
    fn wait_or_stop(&mut self) -> bool {
        loop {
            let ready = readable(&[self.exits.as_raw_fd(), CONTROL_FD], None);
            if ready[0] {
                self.exited = true;
                return false;
            }
            if ready[1] {
                let mut b = [0u8; 64];
                // SAFETY: reads into a buffer of ours.
                let n = unsafe { libc::read(CONTROL_FD, b.as_mut_ptr().cast(), b.len()) };
                let again = n == -1
                    && matches!(
                        std::io::Error::last_os_error().raw_os_error(),
                        Some(libc::EINTR) | Some(libc::EAGAIN)
                    );
                if !again {
                    // A line (`stop`), the end of file (the speaker gone), or an error.
                    return true;
                }
            }
        }
    }

    /// Reaps it (once it exited): its wait status. Its pid, and its group's id, may be another
    /// process's from now on.
    fn reap(self) -> i32 {
        let mut status = 0;
        loop {
            // SAFETY: waits for a child of ours.
            let r = unsafe { libc::waitpid(self.pid, &mut status, 0) };
            if r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return status;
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
fn group_gone(pgid: libc::pid_t, limit: Duration) -> bool {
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
fn cancel(argv: &[OsString]) {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    let Ok(mut c) = Unreaped::spawn(&mut cmd) else {
        return;
    };
    if !c.wait_exit(CANCEL_WAIT, false) {
        c.kill_group();
        if !c.wait_exit(LEADER_WAIT, true) {
            return;
        }
    }
    c.kill_group();
    c.reap();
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

/// Says `line` on the control socket (nothing when the speaker is gone).
fn tell(line: &str) {
    // SAFETY: writes a buffer of ours; SIGPIPE is ignored.
    unsafe {
        libc::write(CONTROL_FD, line.as_ptr().cast(), line.len());
    }
}

/// Makes the entry hold `what`, only that.
fn record(what: &str) {
    // SAFETY: truncates and writes the entry's descriptor, from a buffer of ours.
    unsafe {
        libc::ftruncate(ENTRY_FD, 0);
        libc::pwrite(ENTRY_FD, what.as_ptr().cast(), what.len(), 0);
    }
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
    fn its_arguments_are_parsed_or_refused() {
        let a = |s: &[&str]| parse(s.iter().map(OsString::from).collect());
        assert_eq!(
            a(&["--entry", "--cancel", "spd-say", "--cancel", "-C", "--", "p", "-x", "--"]),
            Ok(Args {
                entry: true,
                cancel: vec!["spd-say".into(), "-C".into()],
                program: "p".into(),
                args: vec!["-x".into(), "--".into()],
            })
        );
        assert!(a(&["--"]).is_err());
        assert!(a(&["p"]).is_err());
        assert!(a(&["--cancel"]).is_err());
    }

    /// Every signal of the guard's goes through [`Unreaped::kill_group`] (a group whose leader
    /// is an unreaped child of its own); the only other `kill` checks (signal 0). Nothing of
    /// the speaker's ([`crate::engine`]) signals a process at all.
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
        ] {
            assert!(!engine.contains(signal), "the speaker signals: {signal}");
        }
    }
}
