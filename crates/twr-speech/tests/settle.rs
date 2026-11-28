//! A speaker's stop and quit say the engine is silent only once the guard of each utterance
//! it stopped or saw end said that utterance's process group is empty. In a process of its
//! own: what is left of a process's utterances is that whole process's to wait for (and one
//! never confirmed stays so).

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::time::Duration;

use twr_core::speech::Origin;
use twr_speech::engine::{set_guard, test_guard, CommandEngine};
use twr_speech::player::{Msg, Player};
use twr_speech::Prefs;

/// The guard of this binary's utterances ([`test_guard`]): runs the guard when the binary is
/// started as one, else nothing.
#[test]
fn guard_entry() {
    twr_speech::guard::test_entry();
}

/// Waits up to 10 s for `path` to hold a pid (one line): that pid.
async fn pid_in(path: &Path) -> i32 {
    for _ in 0..1000 {
        if let Some(pid) = std::fs::read_to_string(path)
            .ok()
            .filter(|s| s.ends_with('\n'))
            .and_then(|s| s.trim().parse().ok())
        {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no pid in {path:?}");
}

/// A `[speech] command` that writes its pid to `<dir>/pid<n>` (`n` its run), then waits for
/// `<dir>/joined<n>` and exits 0 the first time (said to its end), goes on speaking after. Meanwhile the test puts a process of its
/// own in the utterance's group: once the guard killed the group it lingers (a zombie of the
/// test until reaped), as a program of the utterance that is not gone yet.
fn lingering_command(dir: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("say-it");
    let src = dir.join("say-it.src");
    std::fs::write(
        &src,
        format!(
            "#!/bin/sh\ncat > /dev/null\nn=$(ls {d} | grep -c '^pid')\necho $$ > {d}/pid$n.tmp\nmv {d}/pid$n.tmp {d}/pid$n\nwhile [ ! -f {d}/joined$n ]; do sleep 0.01; done\n[ $n -eq 0 ] || exec sleep 300\nexit 0\n",
            d = dir.display()
        ),
    )
    .unwrap();
    // Written through a copy: no descriptor of ours open for writing when it is run.
    assert!(std::process::Command::new("cp")
        .arg(&src)
        .arg(&p)
        .status()
        .unwrap()
        .success());
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// Puts a process of the test's own (`sleep 30`) in the group of the utterance whose program
/// wrote `<dir>/pid<n>`, then lets the program go on: the process to reap once checked.
async fn join_group(dir: &Path, n: usize) -> std::process::Child {
    let program = pid_in(&dir.join(format!("pid{n}"))).await;
    // SAFETY: getpgid only reads.
    let pgid = unsafe { libc::getpgid(program) };
    assert!(pgid > 1, "{pgid}");
    let child = std::process::Command::new("sleep")
        .arg("30")
        .process_group(pgid)
        .spawn()
        .unwrap();
    std::fs::write(dir.join(format!("joined{n}")), "").unwrap();
    child
}

/// A command's chunk remains pending while its guard waits for the group, and a quit
/// confirms silence after the group is gone. A stop (the chunk cut short) and the quit
/// after it also wait for the group. If a guard dies before it reports the outcome, the
/// utterance remains unconfirmed.
#[tokio::test]
async fn a_quit_is_silent_only_once_the_utterances_group_is_empty() {
    set_guard(test_guard("guard_entry"));
    let dir = tempfile::tempdir().unwrap();
    let program = lingering_command(dir.path());
    let engine = CommandEngine::new(vec![program.display().to_string()]).unwrap();
    let mut p = Player::new(Box::new(engine), Prefs::default());
    p.machine.set_live("w", true);
    p.machine
        .push(Msg::new("w", "T", 1, vec!["hello".into()], Origin::Live));
    p.sync().await;
    let mut lingering = tokio::select! {
        _ = p.next_done() => panic!("the chunk ended before its group was set up"),
        l = join_group(dir.path(), 0) => l,
    };
    let early = tokio::time::timeout(Duration::from_millis(450), p.next_done()).await;
    lingering.wait().unwrap();
    assert!(
        early.is_err(),
        "the chunk ended while its group still existed"
    );
    tokio::time::timeout(Duration::from_secs(10), p.next_done())
        .await
        .expect("the chunk ended after the group emptied");
    assert_eq!(p.machine.error(), None, "said to its end");
    p.sync().await;
    p.silence().await.unwrap();

    // A chunk stopped: its stop waits for its group, the quit after it too.
    p.machine
        .push(Msg::new("w", "T", 2, vec!["again".into()], Origin::Live));
    p.sync().await;
    let mut lingering = tokio::select! {
        _ = p.next_done() => panic!("it ended"),
        l = join_group(dir.path(), 1) => l,
    };
    p.machine.stop();
    p.sync().await;
    assert!(p.silence().await.is_err());
    lingering.wait().unwrap();
    p.silence().await.unwrap();

    // One whose guard is killed before it could say: never confirmed, nor after.
    p.machine.push(Msg::new(
        "w",
        "T",
        3,
        vec!["once more".into()],
        Origin::Live,
    ));
    p.sync().await;
    let pid2 = dir.path().join("pid2");
    let program = tokio::select! {
        _ = p.next_done() => panic!("it ended"),
        program = pid_in(&pid2) => program,
    };
    std::fs::write(dir.path().join("joined2"), "").unwrap();
    let guard = parent_of(program);
    // SAFETY: the guard is this process's child (the player's), not reaped yet.
    unsafe {
        libc::kill(guard, libc::SIGKILL);
    }
    p.machine.stop();
    p.sync().await;
    let e = p.silence().await.unwrap_err();
    assert!(e.to_string().contains("not confirmed"), "{e}");
    // The program this test made play on, alone: its group killed by the test.
    // SAFETY: the group of a program this test started, still running (`sleep 300`).
    unsafe {
        libc::kill(-program, libc::SIGKILL);
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(p.silence().await.is_err(), "confirmed later");
}

/// The parent of process `pid` (`ps`).
fn parent_of(pid: i32) -> i32 {
    let out = std::process::Command::new("ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}
