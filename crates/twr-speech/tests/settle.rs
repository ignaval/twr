//! A speaker's stop and quit say the engine is silent only once the process group of each
//! utterance it stopped or saw end is empty. In a process of its own: what is left of a
//! process's utterances is that whole process's to wait for.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::time::Duration;

use twr_core::speech::Origin;
use twr_speech::engine::CommandEngine;
use twr_speech::player::{Msg, Player};
use twr_speech::Prefs;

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
/// own in the utterance's group: once the group is killed it lingers (a zombie of the test
/// until reaped), as a program of the utterance that is not gone yet.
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

/// A quit after a chunk said to its end (`say` or a `command`, whose stop has nothing else
/// to do) is not silent while a process of that utterance's group is still there, and is once
/// it is gone. So is a stop (the chunk cut short), and the quit after it.
#[tokio::test]
async fn a_quit_is_silent_only_once_the_utterances_group_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let program = lingering_command(dir.path());
    let engine = CommandEngine::new(vec![program.display().to_string()]).unwrap();
    let mut p = Player::new(Box::new(engine), Prefs::default());
    p.machine.set_live("w", true);
    p.machine
        .push(Msg::new("w", "T", 1, vec!["hello".into()], Origin::Live));
    p.sync().await;
    // (The chunk's program starts as the player waits for it.)
    let (done, mut lingering) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(10), p.next_done()),
        join_group(dir.path(), 0)
    );
    done.expect("the chunk ended");
    assert_eq!(p.machine.error(), None, "said to its end");
    p.sync().await;
    let e = p.silence().await.unwrap_err();
    assert!(e.to_string().contains("still running"), "{e}");
    // Not silent until it is gone, however often asked.
    assert!(p.silence().await.is_err());
    lingering.wait().unwrap();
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
}
