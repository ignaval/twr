//! Landing: merging a thread's branch into its base on the user's word (`thread.land`,
//! `twr-hub` `hub::land`).
//!
//! What the box that owns the repository is asked ([`LandRequest`], through
//! [`GitOps::land_plan`](crate::git::GitOps::land_plan),
//! [`land_apply`](crate::git::GitOps::land_apply) and
//! [`land_find`](crate::git::GitOps::land_find)) and answers, and what a land card and its
//! answer say ([`LandItem`], [`LandResult`]), in the form clients read.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::event::{Event, EventBody, JsonMap, HUB_THREAD};

/// `ext.twr` key of a land card: the hub's own question on [`HUB_THREAD`] asking the user to
/// confirm merging one or more threads' branches into their bases (`thread.land`). Its value is
/// a [`LandCard`]. Like a confirm card ([`crate::event::is_confirm_card`]), only the user
/// answers it.
pub const LAND_KEY: &str = "land";

/// `ext.twr` key of the `attention.resolved` of a land card the user confirmed: what came of
/// it ([`LandResult`]).
pub const LANDED_KEY: &str = "landed";

/// Most threads one card lands.
pub const LAND_THREADS_MAX: usize = 8;

/// Most commits a [`LandPlan`] and a [`LandItem`] list, newest first; `commit_count` counts all.
pub const LAND_COMMITS_MAX: usize = 20;

/// Longest commit subject a plan lists, in characters (longer ones are cut, ending in `…`).
pub const LAND_SUBJECT_MAX: usize = 200;

/// The landing ops ([`crate::runner::Op::LandPlan`], [`crate::runner::Op::LandApply`],
/// [`crate::runner::Op::LandFind`], [`crate::runner::Op::LandAhead`]) a runner takes, as [`crate::runner::Inventory::land`] says:
/// the hub sends them only to a runner whose inventory names this version or a later one.
pub const LAND_VERSION: u32 = 1;

/// What is to be landed, on the box that owns the repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandRequest {
    /// The thread's name, for the sentences a refusal is written in and the merge's message.
    pub thread: String,
    /// The repository, as the thread records it: a worktree that is not one of it lands
    /// nothing.
    pub repo: PathBuf,
    /// The thread's own worktree.
    pub worktree: PathBuf,
    /// Its recorded branch, without `refs/heads/` (`twr/api`).
    pub branch: String,
    /// Its base as the hub knows it: a branch's short name (the project's `base`), or what the
    /// thread's worktree was created from, fully qualified (`refs/heads/main`,
    /// `refs/remotes/origin/dev`) or a commit id.
    pub base: String,
}

/// A commit a landing brings to its base.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandCommit {
    /// Its full id.
    pub id: String,
    /// Its subject line.
    pub subject: String,
}

/// What landing a branch would do now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandPlan {
    /// The base, a local branch, without `refs/heads/`.
    pub base: String,
    /// The branch's commit.
    pub tip: String,
    /// The base's commit.
    pub base_tip: String,
    /// The commits the base lacks, newest first, at most [`LAND_COMMITS_MAX`].
    pub commits: Vec<LandCommit>,
    /// How many commits the base lacks.
    pub commit_count: u64,
    /// Files the landing changes on the base.
    pub files: u64,
    /// Lines it adds there (binary files count none).
    pub insertions: u64,
    /// Lines it removes there.
    pub deletions: u64,
    /// The base has nothing the branch lacks: landing moves it to the branch's commit. Else a
    /// merge commit is made.
    pub fast_forward: bool,
    /// The checkout the base is checked out in, which moves along; `None`: in none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout: Option<PathBuf>,
}

/// What [`GitOps::land_plan`](crate::git::GitOps::land_plan) found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LandCheck {
    /// It can land, cleanly.
    Ready {
        /// What it would do.
        plan: LandPlan,
    },
    /// The base has every commit of the branch already.
    Contained {
        /// The base, without `refs/heads/`.
        base: String,
    },
    /// It can't land now.
    Refused {
        /// Why and what to do, in one sentence naming the thread (`api has 2 uncommitted
        /// files: ask it to commit them first`).
        why: String,
    },
}

/// A landing to make: what the user confirmed ([`LandPlan`]'s commits), checked again first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandApply {
    /// What to land.
    pub request: LandRequest,
    /// The branch's commit the user confirmed: moved since, nothing lands.
    pub tip: String,
    /// The base's commit it lands on: what the card said, or what an earlier landing of the
    /// same card left. Moved since, nothing lands.
    pub base_tip: String,
    /// The land card, named in the base's reflog so that a landing a crash left unrecorded is
    /// found again ([`GitOps::land_find`](crate::git::GitOps::land_find)).
    pub card: String,
}

/// A landing that was made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandDone {
    /// The base, without `refs/heads/`.
    pub base: String,
    /// The base's commit now.
    pub commit: String,
    /// The base's commit before.
    pub previous: String,
    /// The commits it gained from the branch (the merge commit itself not counted).
    pub commit_count: u64,
    /// Files it changed on the base.
    pub files: u64,
}

/// What [`GitOps::land_apply`](crate::git::GitOps::land_apply) did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LandOutcome {
    /// It landed.
    Landed {
        /// What was made.
        done: LandDone,
    },
    /// Nothing landed: the base is where it was.
    Refused {
        /// Why and what to do, in one sentence naming the thread.
        why: String,
    },
}

/// What to look for in a base after a crash or a lost connection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandFind {
    /// The repository.
    pub repo: PathBuf,
    /// The thread's branch, without `refs/heads/`.
    pub branch: String,
    /// The base, without `refs/heads/`.
    pub base: String,
    /// The branch's commit the card is about.
    pub tip: String,
    /// The base's commit the card names, taken for the one before the landing when the reflog
    /// holds none.
    pub base_tip: String,
    /// The land card.
    pub card: String,
}

/// What [`GitOps::land_find`](crate::git::GitOps::land_find) found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LandFound {
    /// The card's landing was made (the base's reflog names the card and the branch).
    Landed {
        /// What was made.
        done: LandDone,
    },
    /// This card did not land it, but the base has the commit: it got there another way.
    Contained,
    /// The base lacks the commit.
    Absent,
}

/// How far a thread's branch is ahead of its base, asked when the thread's checkout can't say:
/// parked, detached, or on another branch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BranchAsk {
    /// The repository.
    pub repo: PathBuf,
    /// The branch, without `refs/heads/`.
    pub branch: String,
    /// The base as [`LandRequest::base`] has it, a remote-tracking branch included.
    pub base: String,
}

/// The answer to a [`BranchAsk`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BranchAhead {
    /// The commits the branch has that the base lacks; `None`: one of them is not there.
    pub commits: Option<u64>,
}

/// The base's reflog message of a landing of `branch` for `card`.
pub fn reflog_message(branch: &str, card: &str) -> String {
    format!("twr: land {branch} (card {card})")
}

/// Who asked for a land card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LandBy {
    /// The user, from a client.
    #[default]
    User,
    /// The orchestrator, for the user.
    Orchestrator,
}

/// One thread of a land card, as it was when the card was raised.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandItem {
    /// The thread's id.
    pub thread: String,
    /// Its name.
    pub name: String,
    /// Its project's name.
    pub project: Option<String>,
    /// Its branch, without `refs/heads/`.
    pub branch: String,
    /// The base it lands on, without `refs/heads/`.
    pub base: String,
    /// The branch's commit: the card lands this one and no other.
    pub tip: String,
    /// The base's commit.
    pub base_tip: String,
    /// The commits the base lacks, newest first, at most [`LAND_COMMITS_MAX`].
    pub commits: Vec<LandCommit>,
    /// How many there are.
    pub commit_count: u64,
    /// Files the landing changes on the base.
    pub files: u64,
    /// Lines it adds there.
    pub insertions: u64,
    /// Lines it removes there.
    pub deletions: u64,
    /// What a review of its work left open.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open_risks: Vec<String>,
}

/// A land card's `ext.twr.land`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandCard {
    /// Who asked for it.
    pub by: LandBy,
    /// The threads, in the order they land.
    pub threads: Vec<LandItem>,
}

/// A thread a land card landed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandedThread {
    /// Its id.
    pub thread: String,
    /// Its name.
    pub name: String,
    /// The base it landed on, without `refs/heads/`.
    pub base: String,
    /// The base's new commit.
    pub commit: String,
    /// The commits the base gained from it.
    pub commit_count: u64,
}

/// A thread a confirmed land card did not land.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandRefused {
    /// Its id.
    pub thread: String,
    /// Its name.
    pub name: String,
    /// Why and what to do, in one sentence.
    pub why: String,
}

/// What came of a confirmed land card: its `attention.resolved`'s `ext.twr.landed`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LandResult {
    /// The threads that landed, in order.
    pub landed: Vec<LandedThread>,
    /// The threads that did not.
    pub refused: Vec<LandRefused>,
}

/// The land card `ext` raised on `thread`, if it is one.
pub fn land_card(thread: &str, ext: &Option<JsonMap>) -> Option<LandCard> {
    if thread != HUB_THREAD {
        return None;
    }
    let v = ext.as_ref()?.get("twr")?.get(LAND_KEY)?;
    (!v.is_null())
        .then(|| serde_json::from_value(v.clone()).ok())
        .flatten()
}

/// What came of the land card `ev` resolves, if it resolves one that was confirmed.
pub fn land_result(ev: &Event) -> Option<LandResult> {
    let EventBody::AttentionResolved(p) = &ev.body else {
        return None;
    };
    if ev.thread != HUB_THREAD {
        return None;
    }
    let v = p.ext.as_ref()?.get("twr")?.get(LANDED_KEY)?;
    (!v.is_null())
        .then(|| serde_json::from_value(v.clone()).ok())
        .flatten()
}

/// `n thing(s)`: `1 commit`, `3 files`.
pub fn counted(n: u64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// A commit id in short, for people (7 characters).
pub fn short_id(id: &str) -> &str {
    id.get(..7).unwrap_or(id)
}

/// A landing in words: `api landed on main: 3 commits, 5 files (1a2b3c4)`.
pub fn landed_line(name: &str, base: &str, commit: &str, commits: u64, files: u64) -> String {
    format!(
        "{name} landed on {base}: {}, {} ({})",
        counted(commits, "commit"),
        counted(files, "file"),
        short_id(commit)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The card and its result read as clients read them (the contract of `docs/worktrees.md`).
    #[test]
    fn cards_and_results_have_the_documented_form() {
        let card = LandCard {
            by: LandBy::Orchestrator,
            threads: vec![LandItem {
                thread: "t1".into(),
                name: "api".into(),
                branch: "twr/api".into(),
                base: "main".into(),
                tip: "a".repeat(40),
                base_tip: "b".repeat(40),
                commits: vec![LandCommit {
                    id: "a".repeat(40),
                    subject: "Add it".into(),
                }],
                commit_count: 1,
                files: 2,
                insertions: 3,
                deletions: 4,
                ..Default::default()
            }],
        };
        let v = serde_json::to_value(&card).unwrap();
        assert_eq!(
            v,
            json!({"by": "orchestrator", "threads": [{
                "thread": "t1", "name": "api", "project": null, "branch": "twr/api",
                "base": "main", "tip": "a".repeat(40), "base_tip": "b".repeat(40),
                "commits": [{"id": "a".repeat(40), "subject": "Add it"}],
                "commit_count": 1, "files": 2, "insertions": 3, "deletions": 4}]})
        );
        let ext = json!({"twr": {"land": v}}).as_object().cloned();
        assert_eq!(land_card(HUB_THREAD, &ext), Some(card));
        assert_eq!(land_card("t1", &ext), None);
        let null = json!({"twr": {"land": null}}).as_object().cloned();
        assert_eq!(land_card(HUB_THREAD, &null), None);
        assert_eq!(land_card(HUB_THREAD, &None), None);
    }

    #[test]
    fn a_landing_in_words() {
        assert_eq!(
            landed_line("api", "main", "1a2b3c4d5e", 3, 5),
            "api landed on main: 3 commits, 5 files (1a2b3c4)"
        );
        assert_eq!(
            landed_line("api", "main", "1a2b3c4d5e", 1, 1),
            "api landed on main: 1 commit, 1 file (1a2b3c4)"
        );
    }
}
