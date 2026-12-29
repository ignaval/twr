//! Landing a thread's branch on its base ([`GitOps::land_plan`](twr_core::git::GitOps::land_plan),
//! [`land_apply`](twr_core::git::GitOps::land_apply),
//! [`land_find`](twr_core::git::GitOps::land_find)).
//!
//! **What it checks** ([`LocalGit::inspect`], once for the card and again when it is
//! confirmed): the worktree is the thread's own linked worktree of its repository, on the
//! thread's branch, with nothing uncommitted and no merge or rebase under way; the base is a
//! local branch; the branch has commits the base lacks, and they change something there; they
//! merge without a conflict (`git merge-tree`, by the branch's own attributes, as the merge
//! readiness clients show); and the checkout the base is in, if any, can move along.
//!
//! **What it makes.** The base fast-forwarded to the branch's commit when it has nothing the
//! branch lacks; else a merge commit of the base and the branch, from the very tree
//! `merge-tree` made (`git commit-tree`: no hook runs, no driver runs again). Its author and
//! committer are the `user.name` and `user.email` of the user's git config (twr invents none),
//! and it is never signed: a signing program could wait for a passphrase no one is asked for,
//! and `gpg.program` may be the repository's.
//!
//! **In which order.** As `git merge` does it: first the files and index of the base's checkout
//! (`git read-tree -m -u <old> <new>`, which checks every file it replaces before it writes
//! any), then the branch itself, by compare and swap (`git update-ref <ref> <new> <old>`). So
//! nothing in between shows the landing undone: a checkout moved whose branch is not yet shows
//! the landed changes as staged. When the branch moved meanwhile, the checkout is put back.
//! When twr is killed in between, landing again finds the checkout holding exactly the merge's
//! result, staged, and goes on from there ([`Checkout::moved`]).
//!
//! **What it never overwrites.** A checkout with staged or unstaged changes, with a merge,
//! rebase, cherry-pick, revert or bisection under way, or with a file git does not track (one
//! it ignores included, which git itself would overwrite) where the landing puts one, refuses
//! it; so does a changed file whose edits `git status` does not show. Untracked files
//! elsewhere stay as they are. A checkout whose changed files go through a filter the
//! repository's own config defines (twr runs none) is refused too: they would be written
//! unfiltered.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context};
use twr_core::git::{quote_path, valid_commit_id};
use twr_core::land::{
    counted, reflog_message, BranchAhead, BranchAsk, LandApply, LandCheck, LandCommit, LandDone,
    LandFind, LandFound, LandOutcome, LandPlan, LandRequest, LAND_COMMITS_MAX, LAND_SUBJECT_MAX,
};

use super::{
    is_absent, may_exist, path_of, record_of, trim_newline, worktree_records, LocalGit, Mode,
    MAX_REF_BYTES,
};
use crate::workdirs::{ChangeKind, CHANGE_WAIT};

/// Most entries of the base's reflog a search for a landing reads, newest first.
const REFLOG_MAX: usize = 500;

/// Most conflicting files a refusal names.
const CONFLICTS_NAMED: usize = 3;

/// A landing that can be made.
struct Ready {
    plan: LandPlan,
    /// What the base holds once landed.
    tree: String,
    checkout: Option<Checkout>,
}

/// The checkout the base is in.
struct Checkout {
    path: PathBuf,
    /// Its files and index are the landing's result already (staged, nothing else changed): a
    /// landing was stopped before it moved the branch.
    moved: bool,
}

/// What [`LocalGit::inspect`] found.
enum Inspected {
    Ready(Box<Ready>),
    Contained(String),
    Refused(String),
}

/// Returns a refusal from [`LocalGit::inspect`].
macro_rules! refuse {
    ($($arg:tt)*) => {
        return Ok(Inspected::Refused(format!($($arg)*)))
    };
}

/// What git is in the middle of in the work tree whose git directory is `git_dir`, if anything.
fn under_way(git_dir: &Path) -> Option<&'static str> {
    [
        ("rebase-merge", "a rebase"),
        ("rebase-apply", "a rebase"),
        ("MERGE_HEAD", "a merge"),
        ("CHERRY_PICK_HEAD", "a cherry-pick"),
        ("REVERT_HEAD", "a revert"),
        ("BISECT_LOG", "a bisection"),
    ]
    .into_iter()
    .find(|(file, _)| may_exist(&git_dir.join(file)))
    .map(|(_, what)| what)
}

/// Whether the work tree whose git directory is `git_dir` is rebasing branch `full`
/// (`refs/heads/main`), or moves it when its rebase ends (`--update-refs`): its `HEAD` is
/// detached meanwhile, so git lists the branch as checked out nowhere.
fn rebases(git_dir: &Path, full: &str) -> bool {
    let holds = |file: &str| {
        std::fs::read(git_dir.join(file))
            .is_ok_and(|raw| raw.split(|b| *b == b'\n').any(|l| l == full.as_bytes()))
    };
    holds("rebase-merge/head-name")
        || holds("rebase-apply/head-name")
        || holds("rebase-merge/update-refs")
}

/// The files `names` for a sentence: all of them when few, else the first ones and how many
/// more.
fn named(names: &[String]) -> String {
    let shown = names
        .iter()
        .take(CONFLICTS_NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    match names.len().saturating_sub(CONFLICTS_NAMED) {
        0 => shown,
        n => format!("{shown} and {}", counted(n as u64, "more file")),
    }
}

/// `s` on one line, at most `max` characters.
fn one_line(s: &str, max: usize) -> String {
    let s: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    match s.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s,
    }
}

impl LocalGit {
    /// The commit `rev` names in the repository at `dir`, if any.
    async fn commit_at(&self, dir: &Path, rev: &str) -> anyhow::Result<Option<String>> {
        let out = self
            .git(
                dir,
                [
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    "--end-of-options",
                    &format!("{rev}^{{commit}}"),
                ],
            )
            .await?;
        let id = out.text().trim().to_string();
        Ok((out.ok && valid_commit_id(&id)).then_some(id))
    }

    /// Whether the repository of `dir` lists the ref `full` under exactly that name.
    async fn is_spelled(&self, dir: &Path, full: &str) -> anyhow::Result<bool> {
        let out = self
            .git(dir, ["for-each-ref", "--format=%(refname)", "refs/heads/"])
            .await?
            .into_stdout_bytes("git for-each-ref")?;
        Ok(out.split(|b| *b == b'\n').any(|r| r == full.as_bytes()))
    }

    /// [`GitOps::branch_ahead`](twr_core::git::GitOps::branch_ahead).
    pub(super) async fn ahead_of_base(self, ask: BranchAsk) -> anyhow::Result<BranchAhead> {
        let BranchAsk { repo, branch, base } = ask;
        for name in [&branch, &base] {
            if name.is_empty() || name.contains('\0') {
                bail!("invalid ref {name:?}");
            }
        }
        let tip = self
            .commit_at(&repo, &format!("refs/heads/{branch}"))
            .await?;
        let base = self.commit_at(&repo, &base).await?;
        let commits = match tip.zip(base) {
            Some((tip, base)) => Some(self.commits_between(&repo, &base, &tip).await?),
            None => None,
        };
        Ok(BranchAhead { commits })
    }

    /// Whether commit `old` is `new` or an ancestor of it.
    async fn is_ancestor(&self, dir: &Path, old: &str, new: &str) -> anyhow::Result<bool> {
        let out = self
            .git(dir, ["merge-base", "--is-ancestor", old, new])
            .await?;
        match out.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(out.error("git merge-base --is-ancestor")),
        }
    }

    /// Whether `commit` is what landing `tip` on `previous` makes: `tip` itself
    /// (fast-forward), or their merge.
    async fn lands(
        &self,
        dir: &Path,
        commit: &str,
        previous: &str,
        tip: &str,
    ) -> anyhow::Result<bool> {
        if commit == tip {
            return self.is_ancestor(dir, previous, tip).await;
        }
        let out = self
            .git(dir, ["rev-list", "--parents", "--max-count=1", commit])
            .await?
            .into_stdout("git rev-list --parents")?;
        Ok(out.split_whitespace().skip(1).eq([previous, tip]))
    }

    /// How many commits `to` has that `from` lacks.
    async fn commits_between(&self, dir: &Path, from: &str, to: &str) -> anyhow::Result<u64> {
        self.git(dir, ["rev-list", "--count", &format!("{from}..{to}")])
            .await?
            .into_stdout("git rev-list --count")?
            .trim()
            .parse()
            .context("reading git rev-list --count")
    }

    /// Files, lines added and lines removed from tree or commit `from` to `to`.
    async fn stat_between(
        &self,
        dir: &Path,
        from: &str,
        to: &str,
    ) -> anyhow::Result<(u64, u64, u64)> {
        let out = self
            .git(
                dir,
                [
                    "diff-tree",
                    "-r",
                    "-M",
                    "--numstat",
                    "--no-ext-diff",
                    "--no-textconv",
                    from,
                    to,
                ],
            )
            .await?
            .into_stdout("git diff-tree --numstat")?;
        // `<added>\t<removed>\t<path>`, `-` for a binary file; a path with a line break in it is
        // quoted.
        let (mut files, mut added, mut removed) = (0, 0, 0);
        for line in out.lines() {
            let mut f = line.split('\t');
            let (Some(a), Some(r), Some(_)) = (f.next(), f.next(), f.next()) else {
                continue;
            };
            files += 1;
            added += a.parse::<u64>().unwrap_or(0);
            removed += r.parse::<u64>().unwrap_or(0);
        }
        Ok((files, added, removed))
    }

    /// The git directory of the work tree at `dir`, absolute.
    async fn git_dir_of(&self, dir: &Path) -> anyhow::Result<PathBuf> {
        let out = self
            .git(dir, ["rev-parse", "--absolute-git-dir"])
            .await?
            .into_stdout_bytes("git rev-parse --absolute-git-dir")?;
        Ok(path_of(trim_newline(&out)))
    }

    /// Everything a landing needs checked (module docs). `expect`: the branch's and the base's
    /// commits the user confirmed.
    async fn inspect(
        &self,
        req: &LandRequest,
        expect: Option<(&str, &str)>,
    ) -> anyhow::Result<Inspected> {
        let LandRequest {
            thread: t,
            repo,
            worktree,
            branch,
            base,
        } = req;
        if branch.is_empty() || base.is_empty() {
            bail!("a landing names a branch and a base");
        }
        for name in [branch, base] {
            if name.starts_with('-')
                || name.contains('\0')
                || name.len() > MAX_REF_BYTES + "refs/remotes/".len()
            {
                bail!("invalid ref {name:?}");
            }
        }
        // 1. The thread's own worktree, on its branch, with everything committed.
        match std::fs::symlink_metadata(worktree) {
            Ok(m) if m.is_dir() => {}
            Err(e) if is_absent(&e) => {
                refuse!("{t}'s worktree is not on disk: resume {t} first (`twr resume {t}`)")
            }
            Ok(_) => bail!("{} is not a directory", worktree.display()),
            Err(e) => bail!("cannot read {}: {e}", worktree.display()),
        }
        self.check_linked_worktree(repo, worktree)
            .await
            .map_err(|e| {
                anyhow!(
                    "{}",
                    format!("{e:#}").replacen("not deleting", "not landing", 1)
                )
            })?;
        let common = self.common_dir(repo).await?;
        let records = worktree_records(&common)?;
        record_of(&common, &records, worktree, Some(branch), Some(&[]))
            .map_err(|e| anyhow!("not landing {}: {e}", worktree.display()))?
            .ok_or_else(|| {
                anyhow!(
                    "not landing {}: git has no record of it as a worktree",
                    worktree.display()
                )
            })?;
        if let Some(what) = under_way(&self.git_dir_of(worktree).await?) {
            refuse!("{t} is in the middle of {what}: ask it to finish that first");
        }
        if let Some(on) = self.other_checkout(worktree, branch).await? {
            refuse!(
                "{t}'s worktree is on {on}, not on its branch {branch}: ask it to go back to \
                 {branch} first"
            );
        }
        let dirty = self.porcelain(worktree, false, true).await?.dirty_files();
        if dirty > 0 {
            refuse!(
                "{t} has {}: ask it to commit {} first",
                counted(dirty, "uncommitted file"),
                if dirty == 1 { "it" } else { "them" }
            );
        }
        let head = format!("refs/heads/{branch}");
        let Some(tip) = self.commit_at(repo, &head).await? else {
            refuse!("{t}'s branch {branch} has no commits: there is nothing to land");
        };

        // 2. The base, a local branch.
        let short = match base.strip_prefix("refs/heads/") {
            Some(b) => b.to_string(),
            None => {
                let local = !base.starts_with("refs/")
                    && self
                        .commit_at(repo, &format!("refs/heads/{base}"))
                        .await?
                        .is_some();
                let remote = base.strip_prefix("refs/remotes/").or(Some(base));
                let remote = match remote {
                    Some(r) if !local && !r.starts_with("refs/") => self
                        .commit_at(repo, &format!("refs/remotes/{r}"))
                        .await?
                        .map(|_| r),
                    _ => None,
                };
                if local {
                    base.clone()
                } else if let Some(r) = remote.or(base.strip_prefix("refs/remotes/")) {
                    refuse!(
                        "{t}'s base is {r}, a remote branch: push {branch} and open a pull \
                         request instead"
                    )
                } else if base.starts_with("refs/") || valid_commit_id(base) {
                    let what = match base.strip_prefix("refs/tags/") {
                        Some(tag) => format!("the tag {tag}"),
                        None if valid_commit_id(base) => format!("commit {}", &base[..7]),
                        None => base.clone(),
                    };
                    refuse!(
                        "{t} started from {what}, which is no branch to land on: set the \
                         project's `base` to a local branch, or merge {branch} yourself"
                    )
                } else {
                    refuse!(
                        "there is no local branch {base} to land {t} on: create it, or set the \
                         project's `base` to one that is there"
                    )
                }
            }
        };
        if short == *branch {
            refuse!("{t}'s base is its own branch {branch}: there is nothing to land it on");
        }
        let full = format!("refs/heads/{short}");
        let Some(base_tip) = self.commit_at(repo, &full).await? else {
            refuse!(
                "the branch {short} {t} would land on is gone: create it again, or set the \
                 project's `base` to another one"
            );
        };
        // Where names differing in case are one file, git finds `MAIN` for `main`, but its
        // worktrees name the branch as it is spelled: a checkout of it would go unseen here,
        // and be left behind.
        if !self.is_spelled(repo, &full).await? {
            refuse!(
                "there is no local branch spelled exactly {short} to land {t} on: set the \
                 project's `base` to the branch as `git branch` lists it"
            );
        }
        if self.git(repo, ["symbolic-ref", "-q", &full]).await?.ok {
            refuse!(
                "{short} is a name for another branch (a symbolic ref): set the project's `base` \
                 to that branch"
            );
        }
        if let Some((want_tip, want_base)) = expect {
            if tip != want_tip {
                refuse!("{t} has other commits than this card showed: ask to land it again");
            }
            if base_tip != want_base {
                refuse!("{short} moved since this card was raised: ask to land {t} again");
            }
        }

        // 3. Something to land, and how.
        if self.is_ancestor(repo, &tip, &base_tip).await? {
            return Ok(Inspected::Contained(short));
        }
        let commit_count = self.commits_between(repo, &base_tip, &tip).await?;
        let fast_forward = self.is_ancestor(repo, &base_tip, &tip).await?;
        let tree = if fast_forward {
            self.git(
                repo,
                [
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{tip}^{{tree}}"),
                ],
            )
            .await?
            .into_stdout("git rev-parse")?
            .trim()
            .to_string()
        } else {
            let merged = self.merge_tree(worktree, &base_tip, &tip).await?;
            let mut parts = merged.stdout.split(|b| *b == 0);
            let tree = String::from_utf8_lossy(parts.next().unwrap_or_default())
                .trim()
                .to_string();
            match merged.code {
                Some(0) if valid_commit_id(&tree) => tree,
                Some(1) => {
                    let mut files: Vec<String> =
                        parts.filter(|f| !f.is_empty()).map(quote_path).collect();
                    files.dedup();
                    let at = match files.is_empty() {
                        true => String::new(),
                        false => format!(" in {}", named(&files)),
                    };
                    refuse!(
                        "{t} conflicts with {short}{at}: ask it to merge {short} into its branch \
                         and resolve that"
                    );
                }
                _ if merged.stderr.contains("unrelated histories") => {
                    refuse!(
                        "{t}'s branch and {short} have no history in common: merge them yourself"
                    )
                }
                _ if merged.stderr.contains("attr-source") || merged.stderr.contains("usage:") => {
                    refuse!(
                        "the git on this box is too old to merge {t} for you: update git (2.41 \
                         or later), or merge {branch} yourself"
                    )
                }
                _ => return Err(merged.error("git merge-tree")),
            }
        };
        if !fast_forward && self.identity(repo).await?.is_none() {
            refuse!(
                "git has no user.name and user.email to make {t}'s merge commit with: set both \
                 (`git config --global user.name`, `user.email`) on this box, then ask again"
            );
        }
        let (files, insertions, deletions) = self.stat_between(repo, &base_tip, &tree).await?;
        if files == 0 {
            refuse!("{short} already has everything {t} changed: there is nothing to land");
        }

        // 4. Where the base is checked out.
        let checkout = match self
            .base_checkout(t, repo, &common, &short, &base_tip, &tree)
            .await?
        {
            Ok(c) => c,
            Err(why) => return Ok(Inspected::Refused(why)),
        };
        let commits = self.commits_of(repo, &base_tip, &tip).await?;
        Ok(Inspected::Ready(Box::new(Ready {
            plan: LandPlan {
                base: short,
                tip,
                base_tip,
                commits,
                commit_count,
                files,
                insertions,
                deletions,
                fast_forward,
                checkout: checkout.as_ref().map(|c| c.path.clone()),
            },
            tree,
            checkout,
        })))
    }

    /// The commits `to` has that `from` lacks, newest first, at most [`LAND_COMMITS_MAX`].
    async fn commits_of(
        &self,
        dir: &Path,
        from: &str,
        to: &str,
    ) -> anyhow::Result<Vec<LandCommit>> {
        let out = self
            .git(
                dir,
                [
                    "rev-list",
                    &format!("--max-count={LAND_COMMITS_MAX}"),
                    "--topo-order",
                    "--no-commit-header",
                    "--format=%H %s",
                    &format!("{from}..{to}"),
                ],
            )
            .await?
            .into_stdout("git rev-list")?;
        Ok(out
            .lines()
            .filter_map(|l| {
                let (id, subject) = l.split_once(' ').unwrap_or((l, ""));
                valid_commit_id(id).then(|| LandCommit {
                    id: id.to_string(),
                    subject: one_line(subject, LAND_SUBJECT_MAX),
                })
            })
            .collect())
    }

    /// Who the user's git config says makes commits in `repo`; `None` when it does not (git
    /// would make a name up from the machine's).
    async fn identity(&self, repo: &Path) -> anyhow::Result<Option<String>> {
        let out = self
            .git(
                repo,
                [
                    "-c",
                    "user.useConfigOnly=true",
                    "var",
                    "GIT_COMMITTER_IDENT",
                ],
            )
            .await?;
        Ok(out.ok.then(|| out.text().trim().to_string()))
    }

    /// The checkout branch `short` (at `old`) is in, if any, once found fit to move to `tree`;
    /// the inner `Err` is the refusal.
    async fn base_checkout(
        &self,
        t: &str,
        repo: &Path,
        common: &Path,
        short: &str,
        old: &str,
        tree: &str,
    ) -> anyhow::Result<Result<Option<Checkout>, String>> {
        let full = format!("refs/heads/{short}");
        for git_dir in std::iter::once(common.to_path_buf())
            .chain(worktree_records(common)?.into_iter().map(|r| r.admin))
        {
            if rebases(&git_dir, &full) {
                return Ok(Err(format!(
                    "{short} is being rebased in one of its repository's checkouts: finish that \
                     first"
                )));
            }
        }
        let list = self
            .git(repo, ["worktree", "list", "--porcelain", "-z"])
            .await?
            .into_stdout_bytes("git worktree list")?;
        // `worktree <path>\0HEAD <id>\0branch <ref>\0\0`, one group per work tree.
        let mut at = None;
        let mut found: Vec<PathBuf> = Vec::new();
        for line in list.split(|b| *b == 0) {
            if let Some(p) = line.strip_prefix(b"worktree ") {
                at = Some(path_of(p));
            } else if line.strip_prefix(b"branch ") == Some(full.as_bytes()) {
                found.extend(at.take());
            }
        }
        let path = match &found[..] {
            [] => return Ok(Ok(None)),
            [one] => one.clone(),
            _ => {
                return Ok(Err(format!(
                    "{short} is checked out in more than one place ({}): leave it in one",
                    found
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                )))
            }
        };
        let here = path.display();
        // A checkout whose directory is gone would show the landing undone when it is back.
        match self.common_dir(&path).await {
            Ok(c) if c == common => {}
            _ => {
                return Ok(Err(format!(
                    "{short} is checked out at {here}, which can't be read: bring it back, or run \
                     `git worktree prune` if it is gone for good"
                )))
            }
        }
        if let Some(what) = under_way(&self.git_dir_of(&path).await?) {
            return Ok(Err(format!(
                "{short} is checked out at {here}, in the middle of {what}: finish that first"
            )));
        }
        let status = self.porcelain(&path, false, true).await?;
        let changed = status.changed + status.unmerged;
        if changed > 0 {
            // What a landing stopped half-way left: its result staged, and nothing else.
            if status.unmerged == 0 && self.checkout_holds(&path, tree).await? {
                return Ok(Ok(Some(Checkout { path, moved: true })));
            }
            return Ok(Err(format!(
                "{short} is checked out at {here} with {}: commit or stash {} there first",
                counted(changed, "uncommitted file"),
                if changed == 1 { "it" } else { "them" }
            )));
        }
        if let Some(why) = self.in_the_way(t, &path, short, old, tree).await? {
            return Ok(Err(why));
        }
        Ok(Ok(Some(Checkout { path, moved: false })))
    }

    /// Whether the index of the checkout at `path` is exactly `tree` and its tracked files are
    /// as the index has them.
    async fn checkout_holds(&self, path: &Path, tree: &str) -> anyhow::Result<bool> {
        let index = self.git(path, ["write-tree"]).await?;
        if !index.ok || index.text().trim() != tree {
            return Ok(false);
        }
        let diff = self
            .git(
                path,
                [
                    "--no-optional-locks",
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--quiet",
                ],
            )
            .await?;
        Ok(diff.ok)
    }

    /// Why the checkout at `path`, clean at `old`, can't move to `tree` without losing something
    /// or writing files wrong, if so: a file git does not track where the landing puts one, an
    /// edit `git status` does not show in a file it changes, or a filter twr does not run.
    async fn in_the_way(
        &self,
        t: &str,
        path: &Path,
        short: &str,
        old: &str,
        tree: &str,
    ) -> anyhow::Result<Option<String>> {
        let here = path.display();
        let out = self
            .git(
                path,
                [
                    "diff-tree",
                    "-r",
                    "-z",
                    "--no-renames",
                    "--name-status",
                    old,
                    tree,
                ],
            )
            .await?
            .into_stdout_bytes("git diff-tree --name-status")?;
        // `<letter>\0<path>\0`.
        let mut fields = out.split(|b| *b == 0).filter(|f| !f.is_empty());
        let mut added: Vec<Vec<u8>> = Vec::new();
        let mut replaced: HashSet<Vec<u8>> = HashSet::new();
        while let (Some(letter), Some(file)) = (fields.next(), fields.next()) {
            if letter == b"A" {
                added.push(file.to_vec());
            } else {
                replaced.insert(file.to_vec());
            }
        }
        // (Files the landing takes away: one of its own may be where it puts another, `a`
        // becoming `a/b`.)
        let root = path.to_path_buf();
        let (files, tracked) = (added.clone(), replaced.clone());
        let blocked = tokio::task::spawn_blocking(move || {
            files
                .iter()
                .filter_map(|f| untracked_at(&root, f, &tracked))
                .collect::<Vec<_>>()
        })
        .await
        .context("looking for files in the way of a landing")?;
        if !blocked.is_empty() {
            return Ok(Some(format!(
                "landing {t} would overwrite {} in {here}, where {short} is checked out and git \
                 does not track {}: move {} away first",
                named(&blocked),
                if blocked.len() == 1 { "it" } else { "them" },
                if blocked.len() == 1 { "it" } else { "them" },
            )));
        }
        let hidden = self
            .git(path, ["ls-files", "-v", "-z"])
            .await?
            .into_stdout_bytes("git ls-files")?;
        let hidden: Vec<String> = hidden
            .split(|b| *b == 0)
            .filter_map(|rec| {
                let sp = rec.iter().position(|b| *b == b' ')?;
                let (tag, file) = (&rec[..sp], &rec[sp + 1..]);
                let unseen = tag.iter().all(u8::is_ascii_lowercase)
                    || (tag == b"S" && may_exist(&path.join(OsStr::from_bytes(file))));
                (unseen && replaced.contains(file)).then(|| quote_path(file))
            })
            .collect();
        if !hidden.is_empty() {
            return Ok(Some(format!(
                "{} in {here}, where {short} is checked out, may have edits git status does not \
                 show (assume-unchanged or skip-worktree): clear that mark with `git \
                 update-index` first",
                named(&hidden)
            )));
        }
        // The filters turned off for this repository (its own config names them).
        let off: HashSet<Vec<u8>> = self
            .neutralized(&[path.to_path_buf()], false)
            .await?
            .iter()
            .filter_map(|(k, _)| {
                let k = k.as_bytes().strip_prefix(b"filter.")?;
                let dot = k.iter().rposition(|b| *b == b'.')?;
                Some(k[..dot].to_vec())
            })
            .collect();
        if off.is_empty() {
            return Ok(None);
        }
        let mut names = Vec::new();
        for f in added.iter().chain(&replaced) {
            names.extend_from_slice(f);
            names.push(0);
        }
        let args: Vec<OsString> = vec![
            format!("--attr-source={tree}").into(),
            "check-attr".into(),
            "-z".into(),
            "--stdin".into(),
            "filter".into(),
        ];
        let out = self
            .run(path, args, Mode::Read(self.timeouts.read), Some(names))
            .await?
            .into_stdout_bytes("git check-attr")?;
        // `<path>\0filter\0<value>\0`.
        let mut fields = out.split(|b| *b == 0);
        while let (Some(file), Some(_), Some(value)) = (fields.next(), fields.next(), fields.next())
        {
            if off.contains(value) {
                return Ok(Some(format!(
                    "{} goes through the filter {}, which only the repository's own config \
                     defines and twr doesn't run: merge {t}'s branch yourself in {here}",
                    quote_path(file),
                    one_line(&String::from_utf8_lossy(value), 60)
                )));
            }
        }
        Ok(None)
    }

    /// [`GitOps::land_plan`](twr_core::git::GitOps::land_plan).
    pub(super) async fn plan_landing(self, req: LandRequest) -> anyhow::Result<LandCheck> {
        Ok(match self.inspect(&req, None).await? {
            Inspected::Ready(r) => LandCheck::Ready { plan: r.plan },
            Inspected::Contained(base) => LandCheck::Contained { base },
            Inspected::Refused(why) => LandCheck::Refused { why },
        })
    }

    /// [`GitOps::land_apply`](twr_core::git::GitOps::land_apply).
    pub(super) async fn make_landing(self, req: LandApply) -> anyhow::Result<LandOutcome> {
        let LandApply {
            request,
            tip,
            base_tip,
            card,
        } = req;
        let t = &request.thread;
        let refused = |why: String| Ok(LandOutcome::Refused { why });
        let ready = match self.inspect(&request, Some((&tip, &base_tip))).await? {
            Inspected::Ready(r) => *r,
            Inspected::Contained(base) => {
                return refused(format!(
                    "{base} already has every commit of {t}: there is nothing to land"
                ))
            }
            Inspected::Refused(why) => return refused(why),
        };
        let (repo, base) = (&request.repo, &ready.plan.base);
        let full = format!("refs/heads/{base}");
        let commit = if ready.plan.fast_forward {
            tip.clone()
        } else {
            let args: Vec<OsString> = vec![
                "-c".into(),
                "user.useConfigOnly=true".into(),
                "commit-tree".into(),
                "--no-gpg-sign".into(),
                "-p".into(),
                (&base_tip).into(),
                "-p".into(),
                (&tip).into(),
                "-m".into(),
                format!("Merge {} into {base}", request.branch).into(),
                "-m".into(),
                format!("Landed by twr from thread {t}.").into(),
                (&ready.tree).into(),
            ];
            let id = self
                .run(repo, args, Mode::Change(self.timeouts.worktree), None)
                .await?
                .into_stdout("git commit-tree")?
                .trim()
                .to_string();
            if !valid_commit_id(&id) {
                bail!("git commit-tree printed no commit id");
            }
            id
        };
        // The checkout first, then the branch (module docs). No runtime starts in it meanwhile.
        let mut _held = None;
        if let Some(co) = &ready.checkout {
            _held = match self
                .workdirs
                .begin_change(&co.path, ChangeKind::Land, CHANGE_WAIT)
                .await
            {
                Ok(h) => Some(h),
                Err(b) => return refused(format!("{base} can't move now: {b}")),
            };
            if !co.moved {
                if let Err(e) = self.move_checkout(&co.path, &base_tip, &commit).await {
                    let clean = self
                        .porcelain(&co.path, false, true)
                        .await
                        .is_ok_and(|s| s.changed + s.unmerged == 0);
                    let left = match clean {
                        true => "nothing changed there",
                        false => {
                            "look at `git status` there: part of the change may be in its files"
                        }
                    };
                    return refused(format!(
                        "{base} was not moved: its checkout at {} could not be brought up to date \
                         ({}); {left}",
                        co.path.display(),
                        one_line(&format!("{e:#}"), 300)
                    ));
                }
            }
        }
        #[cfg(test)]
        super::between_list_and_run(&repo.join(".git"));
        // From the checkout, so that its own `HEAD` reflog says it too.
        let from = ready.checkout.as_ref().map_or(repo, |c| &c.path);
        // Checked again right before (`--no-deref`: never through a symbolic ref to a branch the
        // card did not name).
        let symbolic = self.git(repo, ["symbolic-ref", "-q", &full]).await?.ok;
        let args: Vec<OsString> = vec![
            "update-ref".into(),
            "--no-deref".into(),
            "--create-reflog".into(),
            "-m".into(),
            reflog_message(&request.branch, &card).into(),
            (&full).into(),
            (&commit).into(),
            (&base_tip).into(),
        ];
        let moved = if symbolic {
            Err(anyhow!("it is a name for another branch now"))
        } else {
            match self
                .run(from, args, Mode::Change(self.timeouts.worktree), None)
                .await
            {
                Ok(out) if out.ok => Ok(()),
                Ok(out) => Err(out.error("git update-ref")),
                Err(e) => Err(e),
            }
        };
        if let Err(e) = moved {
            // What the branch is at says what was done, not how git ended.
            let now = self.commit_at(repo, &full).await?;
            if now.as_deref() != Some(commit.as_str()) {
                let mut why = match now {
                    Some(n) if n != base_tip => {
                        format!("{base} moved while {t} was landing: ask to land {t} again")
                    }
                    _ => format!(
                        "{base} could not be moved ({}): ask to land {t} again",
                        one_line(&format!("{e:#}"), 300)
                    ),
                };
                // Back as it was found. One that held the result already stays: those staged
                // changes are an earlier landing's, or the user's own.
                if let Some(co) = ready.checkout.as_ref().filter(|c| !c.moved) {
                    if let Err(e) = self.move_checkout(&co.path, &commit, &base_tip).await {
                        tracing::error!(checkout = %co.path.display(), error = %format!("{e:#}"), "a landing's checkout could not be put back");
                        why.push_str(&format!(
                            "; its checkout at {} still has {t}'s changes staged (`git reset \
                             --hard` there drops them)",
                            co.path.display()
                        ));
                    }
                }
                return refused(why);
            }
        }
        self.readiness_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        Ok(LandOutcome::Landed {
            done: LandDone {
                base: base.clone(),
                commit,
                previous: base_tip,
                commit_count: ready.plan.commit_count,
                files: ready.plan.files,
            },
        })
    }

    /// Moves the index and files of the clean checkout at `path` from commit `old` to `new`; its
    /// branch stays. Git checks every file first and writes none when one is not as its index
    /// has it, or is in the way.
    async fn move_checkout(&self, path: &Path, old: &str, new: &str) -> anyhow::Result<()> {
        let mode = Mode::Change(self.timeouts.worktree);
        // Files touched without a change count as changed until the index is told (it exits 1
        // when one did change, which `read-tree` finds itself).
        let args = ["update-index", "-q", "--refresh"].map(OsString::from);
        self.run(path, args.to_vec(), mode, None).await?;
        let args =
            ["read-tree", "-m", "-u", "--no-recurse-submodules", old, new].map(OsString::from);
        self.run(path, args.to_vec(), mode, None)
            .await?
            .into_stdout("git read-tree")
            .map(|_| ())
    }

    /// [`GitOps::land_find`](twr_core::git::GitOps::land_find).
    pub(super) async fn find_landing(self, find: LandFind) -> anyhow::Result<LandFound> {
        let LandFind {
            repo,
            branch,
            base,
            tip,
            base_tip,
            card,
        } = find;
        if !valid_commit_id(&tip) || !valid_commit_id(&base_tip) {
            bail!("a landing is looked for by its commits");
        }
        let full = format!("refs/heads/{base}");
        let Some(now) = self.commit_at(&repo, &full).await? else {
            return Ok(LandFound::Absent);
        };
        let log = self
            .git(
                &repo,
                [
                    "log",
                    "-g",
                    "--no-show-signature",
                    "--no-patch",
                    &format!("--max-count={REFLOG_MAX}"),
                    "--format=%H %gs",
                    &full,
                    "--",
                ],
            )
            .await?;
        if log.ok {
            let text = log.text();
            let entries: Vec<(&str, &str)> =
                text.lines().filter_map(|l| l.split_once(' ')).collect();
            let ours = reflog_message(&branch, &card);
            if let Some(k) = entries.iter().position(|(_, message)| *message == ours) {
                let commit = entries[k].0.to_string();
                let previous = entries
                    .get(k + 1)
                    .map_or(base_tip, |(before, _)| before.to_string());
                // Undone since (the base reset): not landed any more. Nor is a commit that is
                // not this landing's, whatever its message says.
                if valid_commit_id(&commit)
                    && self.lands(&repo, &commit, &previous, &tip).await?
                    && self.is_ancestor(&repo, &commit, &now).await?
                {
                    let (files, ..) = self.stat_between(&repo, &previous, &commit).await?;
                    return Ok(LandFound::Landed {
                        done: LandDone {
                            commit_count: self.commits_between(&repo, &previous, &tip).await?,
                            base,
                            commit,
                            previous,
                            files,
                        },
                    });
                }
            }
        }
        match self.commit_at(&repo, &tip).await? {
            Some(_) if self.is_ancestor(&repo, &tip, &now).await? => Ok(LandFound::Contained),
            _ => Ok(LandFound::Absent),
        }
    }
}

/// What git does not track in the checkout at `root` where a landing puts file `file`, if
/// anything ([`quote_path`]): at its path, or a file (a symlink too) where it needs a directory.
/// `replaced`: the tracked files the landing changes or takes away.
fn untracked_at(root: &Path, file: &[u8], replaced: &HashSet<Vec<u8>>) -> Option<String> {
    // Its directories, from the top.
    for (k, _) in file.iter().enumerate().filter(|(_, b)| **b == b'/') {
        let dir = &file[..k];
        match std::fs::symlink_metadata(root.join(OsStr::from_bytes(dir))) {
            Ok(m) if m.is_dir() => {}
            Ok(_) if replaced.contains(dir) => return None,
            Err(e) if is_absent(&e) => return None,
            _ => return Some(quote_path(dir)),
        }
    }
    let at = root.join(OsStr::from_bytes(file));
    match std::fs::symlink_metadata(&at) {
        Err(e) if is_absent(&e) => None,
        // A directory of tracked files the landing takes away, and nothing else in it.
        Ok(m) if m.is_dir() => first_untracked(root, file, replaced),
        _ => Some(quote_path(file)),
    }
}

/// The first file under directory `dir` of the checkout at `root` that is not in `replaced`.
fn first_untracked(root: &Path, dir: &[u8], replaced: &HashSet<Vec<u8>>) -> Option<String> {
    let mut todo = vec![dir.to_vec()];
    while let Some(d) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(OsStr::from_bytes(&d))) else {
            return Some(quote_path(&d));
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return Some(quote_path(&d));
            };
            let mut name = d.clone();
            name.push(b'/');
            name.extend_from_slice(entry.file_name().as_bytes());
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push(name);
            } else if !replaced.contains(&name) {
                return Some(quote_path(&name));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::{Between, BETWEEN_LIST_AND_RUN};
    use super::*;
    use twr_core::git::{GitOps, WorktreeSpec};
    use twr_core::testkit::git::{commit_all, init_repo, merge_tree_writes, run};

    const CARD: &str = "01J00000000000000000000000";

    /// A repository on `main` with `a.txt`, and thread `api`'s worktree on `twr/api`.
    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        repo: PathBuf,
        wt: PathBuf,
        g: LocalGit,
    }

    async fn worktree(g: &LocalGit, root: &Path, repo: &Path, name: &str) -> PathBuf {
        let path = root.join(name);
        g.worktree_create(WorktreeSpec {
            repo: repo.into(),
            path: path.clone(),
            branch: format!("twr/{name}"),
            base: Some("main".into()),
        })
        .await
        .unwrap();
        path
    }

    async fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let g = LocalGit::default();
        let repo = init_repo(&root.join("repo"));
        write(&repo, "a.txt", "one\ntwo\nthree\nfour\nfive\n");
        write(&repo, ".gitignore", "*.log\n");
        commit_all(&repo, "files");
        let wt = worktree(&g, &root, &repo, "api").await;
        Fixture {
            _dir: dir,
            root,
            repo,
            wt,
            g,
        }
    }

    fn write(dir: &Path, file: &str, content: &str) {
        let at = dir.join(file);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, content).unwrap();
    }

    fn read(dir: &Path, file: &str) -> String {
        std::fs::read_to_string(dir.join(file)).unwrap()
    }

    impl Fixture {
        fn request(&self) -> LandRequest {
            LandRequest {
                thread: "api".into(),
                repo: self.repo.clone(),
                worktree: self.wt.clone(),
                branch: "twr/api".into(),
                base: "refs/heads/main".into(),
            }
        }

        fn commit(&self, file: &str, content: &str) {
            write(&self.wt, file, content);
            commit_all(&self.wt, &format!("change {file}"));
        }

        fn at(&self, rev: &str) -> String {
            run(&self.repo, &["rev-parse", rev])
        }

        async fn plan(&self) -> LandPlan {
            match self.g.land_plan(self.request()).await.unwrap() {
                LandCheck::Ready { plan } => plan,
                other => panic!("{other:?}"),
            }
        }

        /// Why it can't land now.
        async fn refused(&self) -> String {
            self.refused_on("refs/heads/main").await
        }

        async fn refused_on(&self, base: &str) -> String {
            let req = LandRequest {
                base: base.into(),
                ..self.request()
            };
            match self.g.land_plan(req).await.unwrap() {
                LandCheck::Refused { why } => why,
                other => panic!("{other:?}"),
            }
        }

        async fn apply(&self, plan: &LandPlan) -> LandOutcome {
            self.g
                .land_apply(LandApply {
                    request: self.request(),
                    tip: plan.tip.clone(),
                    base_tip: plan.base_tip.clone(),
                    card: CARD.into(),
                })
                .await
                .unwrap()
        }

        async fn land(&self) -> LandDone {
            let plan = self.plan().await;
            match self.apply(&plan).await {
                LandOutcome::Landed { done } => done,
                other => panic!("{other:?}"),
            }
        }

        async fn apply_refused(&self, plan: &LandPlan) -> String {
            match self.apply(plan).await {
                LandOutcome::Refused { why } => why,
                other => panic!("{other:?}"),
            }
        }

        async fn find(&self, plan: &LandPlan, card: &str) -> LandFound {
            self.g
                .land_find(LandFind {
                    repo: self.repo.clone(),
                    branch: "twr/api".into(),
                    base: "main".into(),
                    tip: plan.tip.clone(),
                    base_tip: plan.base_tip.clone(),
                    card: card.into(),
                })
                .await
                .unwrap()
        }

        fn status(&self) -> String {
            run(&self.repo, &["status", "--porcelain"])
        }
    }

    /// The base has nothing the branch lacks: it moves to the branch's commit, and so do the
    /// files of the checkout it is in. An untracked file elsewhere there is left alone, and
    /// both reflogs say what moved them.
    #[tokio::test]
    async fn a_base_checked_out_clean_is_fast_forwarded_with_its_files() {
        let f = fixture().await;
        f.commit("a.txt", "ONE\ntwo\nthree\nfour\nfive\n");
        f.commit("new/b.txt", "b\n");
        write(&f.repo, "notes.txt", "mine\n");
        let before = f.at("main");
        let plan = f.plan().await;
        assert!(plan.fast_forward);
        assert_eq!((plan.base.as_str(), plan.commit_count), ("main", 2));
        assert_eq!((plan.files, plan.insertions, plan.deletions), (2, 2, 1));
        assert_eq!(plan.commits[0].subject, "change new/b.txt");
        assert_eq!(plan.commits[0].id, plan.tip);
        assert_eq!(plan.checkout.as_deref(), Some(&*f.repo));
        // Planning moved nothing.
        assert_eq!(f.at("main"), before);
        assert_eq!(f.find(&plan, CARD).await, LandFound::Absent);

        let done = f.land().await;
        assert_eq!(done.commit, plan.tip);
        assert_eq!((done.previous.as_str(), done.commit_count), (&*before, 2));
        assert_eq!(f.at("main"), plan.tip);
        assert_eq!(read(&f.repo, "new/b.txt"), "b\n");
        assert!(read(&f.repo, "a.txt").starts_with("ONE\n"));
        assert_eq!(f.status(), "?? notes.txt");
        let message = format!("twr: land twr/api (card {CARD})");
        for log in ["main", "HEAD"] {
            let first = run(&f.repo, &["reflog", "-1", "--format=%gs", log]);
            assert_eq!(first, message, "{log}");
        }
        // Found again by its card alone; landed, there is nothing left to.
        let other = f.find(&plan, "01J99999999999999999999999").await;
        assert_eq!(other, LandFound::Contained);
        assert_eq!(f.find(&plan, CARD).await, LandFound::Landed { done });
        assert_eq!(
            f.g.land_plan(f.request()).await.unwrap(),
            LandCheck::Contained {
                base: "main".into()
            }
        );
    }

    /// Both sides have commits: a merge commit of the two, by the user's git config, with both
    /// sides' changes; the base's checkout holds them.
    #[tokio::test]
    async fn a_base_that_went_on_gets_a_merge_commit() {
        if !merge_tree_writes() {
            return;
        }
        let f = fixture().await;
        f.commit("a.txt", "ONE\ntwo\nthree\nfour\nfive\n");
        write(&f.repo, "a.txt", "one\ntwo\nthree\nfour\nFIVE\n");
        commit_all(&f.repo, "last line");
        // Someone who signs every commit: a landing is not signed (and asks nothing).
        run(&f.repo, &["config", "commit.gpgsign", "true"]);
        run(&f.repo, &["config", "gpg.program", "/usr/bin/false"]);
        let before = f.at("main");
        let plan = f.plan().await;
        assert!(!plan.fast_forward);
        assert_eq!((plan.commit_count, plan.files), (1, 1));
        let done = f.land().await;
        assert_eq!(f.at("main"), done.commit);
        assert_eq!(f.at("main^1"), before);
        assert_eq!(f.at("main^2"), plan.tip);
        assert_eq!(done.commit_count, 1);
        assert_eq!(
            run(&f.repo, &["log", "-1", "--format=%an <%ae>|%cn|%B", "main"]),
            "twr test <twr-test@example.invalid>|twr test|Merge twr/api into main\n\nLanded by \
             twr from thread api."
        );
        assert_eq!(read(&f.repo, "a.txt"), "ONE\ntwo\nthree\nfour\nFIVE\n");
        assert_eq!(f.status(), "");
        assert_eq!(f.find(&plan, CARD).await, LandFound::Landed { done });
    }

    /// Where the file system takes `MAIN` for `main`, so does git, but the branch's checkout is
    /// listed under `main`: a landing on `MAIN` would move the branch and leave that checkout's
    /// files behind, so it is refused (elsewhere there is no such branch).
    #[tokio::test]
    async fn a_base_spelled_in_another_case_is_refused() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let before = f.at("main");
        for base in ["refs/heads/MAIN", "MAIN"] {
            let why = f.refused_on(base).await;
            assert!(why.contains("MAIN"), "{why}");
        }
        assert_eq!((f.at("main"), f.status()), (before, String::new()));
    }

    /// The branch itself is compared with its base, wherever the worktree's `HEAD` is and
    /// whether it is still there; a branch or base that is gone is not known.
    #[tokio::test]
    async fn a_branch_ahead_of_its_base_is_found_without_its_checkout() {
        let f = fixture().await;
        let ahead = |branch: &str, base: &str| {
            let ask = BranchAsk {
                repo: f.repo.clone(),
                branch: branch.into(),
                base: base.into(),
            };
            let g = f.g.clone();
            async move { g.branch_ahead(ask).await.unwrap().commits }
        };
        assert_eq!(ahead("twr/api", "refs/heads/main").await, Some(0));
        f.commit("b.txt", "b\n");
        run(&f.wt, &["checkout", "-q", "--detach", "main"]);
        assert_eq!(ahead("twr/api", "main").await, Some(1));
        run(
            &f.repo,
            &["worktree", "remove", "--force", f.wt.to_str().unwrap()],
        );
        assert_eq!(ahead("twr/api", "refs/heads/main").await, Some(1));
        assert_eq!(ahead("twr/gone", "main").await, None);
        assert_eq!(ahead("twr/api", "refs/heads/gone").await, None);
    }

    /// A base checked out nowhere just moves.
    #[tokio::test]
    async fn a_base_checked_out_nowhere_moves_alone() {
        let f = fixture().await;
        run(&f.repo, &["switch", "-q", "-c", "elsewhere"]);
        write(&f.repo, "a.txt", "being edited\n");
        f.commit("b.txt", "b\n");
        assert_eq!(f.plan().await.checkout, None);
        let done = f.land().await;
        assert_eq!(f.at("main"), done.commit);
        assert_eq!(read(&f.repo, "a.txt"), "being edited\n");
        assert!(!f.repo.join("b.txt").exists());
    }

    /// A base checked out in a linked worktree moves that one's files.
    #[tokio::test]
    async fn a_base_in_a_linked_worktree_moves_there() {
        let f = fixture().await;
        run(&f.repo, &["switch", "-q", "-c", "elsewhere"]);
        let side = f.root.join("side");
        run(
            &f.repo,
            &["worktree", "add", "-q", side.to_str().unwrap(), "main"],
        );
        f.commit("b.txt", "b\n");
        f.land().await;
        assert_eq!(read(&side, "b.txt"), "b\n");
        assert_eq!(run(&side, &["status", "--porcelain"]), "");
        // Gone from the disk, it would come back showing the next landing undone.
        f.commit("c.txt", "c\n");
        std::fs::rename(&side, f.root.join("away")).unwrap();
        let why = f.refused().await;
        assert!(why.contains("which can't be read: bring it back"), "{why}");
    }

    /// A checkout of the base with work in it keeps it: nothing lands, and the refusal says
    /// where.
    #[tokio::test]
    async fn a_dirty_checkout_of_the_base_refuses() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let before = f.at("main");
        write(&f.repo, "a.txt", "edited\n");
        let here = f.repo.display().to_string();
        let want = format!(
            "main is checked out at {here} with 1 uncommitted file: commit or stash it there first"
        );
        assert_eq!(f.refused().await, want);
        run(&f.repo, &["add", "a.txt"]);
        assert_eq!(f.refused().await, want);
        run(&f.repo, &["reset", "-q", "--hard"]);
        // Between the card and its confirmation.
        let plan = f.plan().await;
        write(&f.repo, "a.txt", "edited\n");
        assert_eq!(f.apply_refused(&plan).await, want);
        assert_eq!(read(&f.repo, "a.txt"), "edited\n");
        assert!(!f.repo.join("b.txt").exists());
        assert_eq!(f.at("main"), before);
        run(&f.repo, &["reset", "-q", "--hard"]);
        // In the middle of a merge.
        std::fs::write(f.repo.join(".git/MERGE_HEAD"), format!("{before}\n")).unwrap();
        let why = f.refused().await;
        assert!(why.contains("in the middle of a merge"), "{why}");
        std::fs::remove_file(f.repo.join(".git/MERGE_HEAD")).unwrap();
        // Being rebased: checked out nowhere by its name, and not moved all the same.
        let state = f.repo.join(".git/rebase-merge");
        std::fs::create_dir(&state).unwrap();
        std::fs::write(state.join("head-name"), "refs/heads/main\n").unwrap();
        run(&f.repo, &["checkout", "-q", "--detach"]);
        let why = f.refused().await;
        assert!(why.starts_with("main is being rebased"), "{why}");
    }

    /// A file git does not track where the landing puts one is never overwritten, one git
    /// ignores (which `git merge` would overwrite) included; nor is one in the place of a
    /// directory, or the other way round.
    #[tokio::test]
    async fn an_untracked_file_in_the_way_refuses() {
        let f = fixture().await;
        write(&f.wt, "out.log", "theirs\n");
        run(&f.wt, &["add", "-f", "out.log"]);
        write(&f.wt, "d/x.txt", "x\n");
        write(&f.wt, "e", "e\n");
        commit_all(&f.wt, "files");
        for (file, named) in [
            ("out.log", "out.log"),
            ("d", "d"),
            ("e/keep.log", "e/keep.log"),
        ] {
            write(&f.repo, file, "mine\n");
            let why = f.refused().await;
            assert_eq!(
                why,
                format!(
                    "landing api would overwrite {named} in {}, where main is checked out and \
                     git does not track it: move it away first",
                    f.repo.display()
                )
            );
            assert_eq!(read(&f.repo, file), "mine\n");
            let top = f.repo.join(file.split('/').next().unwrap());
            if top.is_dir() {
                std::fs::remove_dir_all(top).unwrap();
            } else {
                std::fs::remove_file(top).unwrap();
            }
        }
        f.land().await;
        assert_eq!(read(&f.repo, "out.log"), "theirs\n");
    }

    /// A file becomes a directory, and a directory a file: tracked ones move.
    #[tokio::test]
    async fn tracked_files_change_places() {
        let f = fixture().await;
        write(&f.wt, "p/q.txt", "q\n");
        write(&f.wt, "r", "r\n");
        commit_all(&f.wt, "both");
        f.land().await;
        std::fs::remove_dir_all(f.wt.join("p")).unwrap();
        write(&f.wt, "p", "p\n");
        std::fs::remove_file(f.wt.join("r")).unwrap();
        write(&f.wt, "r/s.txt", "s\n");
        commit_all(&f.wt, "swapped");
        f.land().await;
        assert_eq!(read(&f.repo, "p"), "p\n");
        assert_eq!(read(&f.repo, "r/s.txt"), "s\n");
        assert_eq!(f.status(), "");
    }

    /// An edit `git status` does not show, in a file the landing changes, is not lost.
    #[tokio::test]
    async fn an_edit_hidden_from_status_refuses() {
        let f = fixture().await;
        f.commit("a.txt", "changed\n");
        run(&f.repo, &["update-index", "--assume-unchanged", "a.txt"]);
        write(&f.repo, "a.txt", "mine\n");
        let why = f.refused().await;
        assert!(why.starts_with("a.txt in "), "{why}");
        assert_eq!(read(&f.repo, "a.txt"), "mine\n");
    }

    #[tokio::test]
    async fn a_conflict_names_its_files() {
        if !merge_tree_writes() {
            return;
        }
        let f = fixture().await;
        f.commit("a.txt", "theirs\n");
        write(&f.repo, "a.txt", "ours\n");
        commit_all(&f.repo, "ours");
        assert_eq!(
            f.refused().await,
            "api conflicts with main in a.txt: ask it to merge main into its branch and resolve \
             that"
        );
        // It does, and lands.
        std::process::Command::new("git")
            .arg("-C")
            .arg(&f.wt)
            .args(["merge", "-q", "main"])
            .output()
            .unwrap();
        let why = f.refused().await;
        assert_eq!(
            why,
            "api is in the middle of a merge: ask it to finish that first"
        );
        write(&f.wt, "a.txt", "both\n");
        commit_all(&f.wt, "merged");
        assert!(f.plan().await.fast_forward);
        f.land().await;
        assert_eq!(read(&f.repo, "a.txt"), "both\n");
    }

    /// The branch or the base moved after the card: nothing lands.
    #[tokio::test]
    async fn commits_moved_since_the_card_refuse() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let plan = f.plan().await;
        f.commit("c.txt", "c\n");
        assert_eq!(
            f.apply_refused(&plan).await,
            "api has other commits than this card showed: ask to land it again"
        );
        let plan = f.plan().await;
        write(&f.repo, "z.txt", "z\n");
        commit_all(&f.repo, "went on");
        let before = f.at("main");
        assert_eq!(
            f.apply_refused(&plan).await,
            "main moved since this card was raised: ask to land api again"
        );
        assert_eq!(f.at("main"), before);
    }

    /// The base moves at the last moment, after its checkout's files did: the branch is not
    /// overwritten (compare and swap) and the files go back.
    #[tokio::test]
    async fn a_base_moved_under_the_landing_wins() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let plan = f.plan().await;
        // A commit of someone else's, with the files `main` has.
        let tree = f.at("main^{tree}");
        let other = run(
            &f.repo,
            &["commit-tree", &tree, "-p", "main", "-m", "someone else's"],
        );
        let (repo, to) = (f.repo.clone(), other.clone());
        let hook: Between = Box::new(move || {
            assert_eq!(read(&repo, "b.txt"), "b\n");
            run(&repo, &["update-ref", "refs/heads/main", &to]);
        });
        BETWEEN_LIST_AND_RUN
            .lock()
            .unwrap()
            .push((f.repo.join(".git"), hook));
        assert_eq!(
            f.apply_refused(&plan).await,
            "main moved while api was landing: ask to land api again"
        );
        assert_eq!(f.at("main"), other);
        assert!(!f.repo.join("b.txt").exists());
        assert_eq!(f.status(), "");
    }

    /// The base becomes a name for another branch at the last moment: neither moves.
    #[tokio::test]
    async fn a_base_redirected_under_the_landing_moves_no_other_branch() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let plan = f.plan().await;
        let main = f.at("main");
        let repo = f.repo.clone();
        let hook: Between = Box::new(move || {
            run(&repo, &["branch", "release", "main"]);
            run(
                &repo,
                &["symbolic-ref", "refs/heads/main", "refs/heads/release"],
            );
        });
        BETWEEN_LIST_AND_RUN
            .lock()
            .unwrap()
            .push((f.repo.join(".git"), hook));
        let why = f.apply_refused(&plan).await;
        assert!(why.contains("a name for another branch now"), "{why}");
        assert_eq!(f.at("release"), main);
        assert_eq!(f.at("main"), main);
        assert!(!f.repo.join("b.txt").exists());
    }

    /// The user staged by hand just what the thread did, and the branch can't move: their
    /// staged file stays.
    #[tokio::test]
    async fn a_failed_landing_keeps_what_the_user_staged() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let plan = f.plan().await;
        write(&f.repo, "b.txt", "b\n");
        run(&f.repo, &["add", "b.txt"]);
        let lock = f.repo.join(".git/refs/heads/main.lock");
        std::fs::write(&lock, "").unwrap();
        let why = f.apply_refused(&plan).await;
        assert!(why.starts_with("main could not be moved"), "{why}");
        assert_eq!(f.status(), "A  b.txt");
        assert_eq!(read(&f.repo, "b.txt"), "b\n");
        // Free again, it lands.
        std::fs::remove_file(&lock).unwrap();
        f.land().await;
        assert_eq!(f.status(), "");
    }

    /// A reflog entry that only says it is the landing is none.
    #[tokio::test]
    async fn a_reflog_message_alone_is_no_landing() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let plan = f.plan().await;
        let tree = f.at("main^{tree}");
        let other = run(
            &f.repo,
            &["commit-tree", &tree, "-p", "main", "-m", "someone else's"],
        );
        let message = reflog_message("twr/api", CARD);
        run(
            &f.repo,
            &["update-ref", "-m", &message, "refs/heads/main", &other],
        );
        assert_eq!(f.find(&plan, CARD).await, LandFound::Absent);
    }

    /// A landing killed after it moved the checkout and before it moved the branch: the
    /// checkout shows its changes staged, never undone, and landing again finishes it.
    #[tokio::test]
    async fn a_landing_stopped_half_way_is_finished() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let plan = f.plan().await;
        run(&f.repo, &["read-tree", "-m", "-u", "main", &plan.tip]);
        assert_eq!(f.status(), "A  b.txt");
        assert_eq!(f.find(&plan, CARD).await, LandFound::Absent);
        // Anything else changed there is the user's.
        write(&f.repo, "a.txt", "edited\n");
        assert!(f.refused().await.contains("2 uncommitted files"));
        run(&f.repo, &["checkout", "-q", "--", "a.txt"]);
        f.land().await;
        assert_eq!(f.status(), "");
        assert_eq!(f.at("main"), plan.tip);
    }

    /// What the thread must do first, in its own worktree.
    #[tokio::test]
    async fn an_unfinished_worktree_refuses() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        write(&f.wt, "a.txt", "edited\n");
        assert_eq!(
            f.refused().await,
            "api has 1 uncommitted file: ask it to commit it first"
        );
        write(&f.wt, "new.txt", "new\n");
        assert_eq!(
            f.refused().await,
            "api has 2 uncommitted files: ask it to commit them first"
        );
        run(&f.wt, &["stash", "-q", "-u"]);
        run(&f.wt, &["switch", "-q", "-c", "other"]);
        assert_eq!(
            f.refused().await,
            "api's worktree is on branch other, not on its branch twr/api: ask it to go back to \
             twr/api first"
        );
        run(&f.wt, &["switch", "-q", "twr/api"]);
        std::fs::rename(&f.wt, f.root.join("gone")).unwrap();
        let why = f.refused().await;
        assert!(why.contains("resume api first"), "{why}");
    }

    /// Only onto a local branch.
    #[tokio::test]
    async fn a_base_that_is_no_local_branch_refuses() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let main = f.at("main");
        run(&f.repo, &["update-ref", "refs/remotes/origin/dev", &main]);
        run(&f.repo, &["tag", "v1"]);
        let remote = "api's base is origin/dev, a remote branch: push twr/api and open a pull \
                      request instead";
        assert_eq!(f.refused_on("refs/remotes/origin/dev").await, remote);
        assert_eq!(f.refused_on("origin/dev").await, remote);
        let tag = f.refused_on("refs/tags/v1").await;
        assert!(tag.starts_with("api started from the tag v1"), "{tag}");
        let commit = f.refused_on(&main).await;
        assert!(commit.contains(&main[..7]), "{commit}");
        let gone = f.refused_on("nowhere").await;
        assert!(
            gone.starts_with("there is no local branch nowhere"),
            "{gone}"
        );
        let gone = f.refused_on("refs/heads/nowhere").await;
        assert!(gone.contains("is gone"), "{gone}");
        let own = f.refused_on("twr/api").await;
        assert!(own.contains("its own branch"), "{own}");
        // A short name (a project's `base`) is the local branch.
        let req = LandRequest {
            base: "main".into(),
            ..f.request()
        };
        assert!(matches!(
            f.g.land_plan(req).await.unwrap(),
            LandCheck::Ready { .. }
        ));
    }

    /// A squash merge by hand: the commits are not in the base, but everything they changed is.
    #[tokio::test]
    async fn work_already_there_another_way_is_not_landed_again() {
        if !merge_tree_writes() {
            return;
        }
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        run(&f.repo, &["merge", "-q", "--squash", "twr/api"]);
        commit_all(&f.repo, "squashed");
        assert_eq!(
            f.refused().await,
            "main already has everything api changed: there is nothing to land"
        );
    }

    #[tokio::test]
    async fn a_merge_needs_someone_to_make_it() {
        if !merge_tree_writes() {
            return;
        }
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        write(&f.repo, "c.txt", "c\n");
        commit_all(&f.repo, "went on");
        run(&f.repo, &["config", "user.name", ""]);
        run(&f.repo, &["config", "user.email", ""]);
        let why = f.refused().await;
        assert!(why.contains("no user.name and user.email"), "{why}");
    }

    /// Hooks, filters and merge drivers the repository defines never run: a merge one would do
    /// conflicts, a file one would write in the base's checkout refuses, and hooks are not
    /// asked.
    #[tokio::test]
    async fn what_the_repository_defines_never_runs() {
        if !merge_tree_writes() {
            return;
        }
        let f = fixture().await;
        let marker = f.root.join("ran");
        let touch = |what: &str| format!("echo {what} >> '{}'; cat", marker.display());
        for hook in [
            "reference-transaction",
            "post-checkout",
            "post-merge",
            "pre-merge-commit",
            "commit-msg",
            "post-index-change",
        ] {
            let at = f.repo.join(".git/hooks").join(hook);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            crate::test_support::install(&at, format!("#!/bin/sh\n{}\n", touch(hook)));
        }
        write(
            &f.wt,
            ".gitattributes",
            "*.enc filter=evil\nm.txt merge=evil\n",
        );
        write(&f.wt, "m.txt", "one\n");
        commit_all(&f.wt, "attributes");
        for (k, v) in [
            (
                "core.hooksPath",
                f.repo.join(".git/hooks").display().to_string(),
            ),
            ("filter.evil.clean", touch("clean")),
            ("filter.evil.smudge", touch("smudge")),
            ("merge.evil.driver", touch("merge")),
        ] {
            run(&f.repo, &["config", k, &v]);
        }
        // Hooks alone: it lands.
        f.land().await;
        assert!(!marker.exists(), "{}", read(&f.root, "ran"));
        // Files the filter is for.
        let quiet = ["-c", "core.hooksPath=/dev/null", "-c", "filter.evil.clean="];
        let commit = |dir: &Path, message: &str| {
            run(dir, &[&quiet[..], &["add", "-A"]].concat());
            run(
                dir,
                &[&quiet[..], &["commit", "-q", "-m", message]].concat(),
            );
        };
        write(&f.wt, "s.enc", "secret\n");
        commit(&f.wt, "a filtered file");
        let why = f.refused().await;
        assert!(
            why.starts_with("s.enc goes through the filter evil"),
            "{why}"
        );
        run(
            &f.wt,
            &[&quiet[..], &["reset", "-q", "--hard", "HEAD~1"]].concat(),
        );
        // A file both changed that the merge driver is for.
        write(&f.wt, "m.txt", "theirs\n");
        commit(&f.wt, "theirs");
        write(&f.repo, "m.txt", "ours\n");
        commit(&f.repo, "ours");
        let why = f.refused().await;
        assert!(why.starts_with("api conflicts with main in m.txt"), "{why}");
        assert!(!marker.exists(), "{}", read(&f.root, "ran"));
    }

    /// Two threads on one base land one after the other, the second on what the first left.
    #[tokio::test]
    async fn a_second_thread_lands_on_the_first() {
        if !merge_tree_writes() {
            return;
        }
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let wt = worktree(&f.g, &f.root, &f.repo, "web").await;
        write(&wt, "w.txt", "w\n");
        commit_all(&wt, "web");
        let tip = run(&wt, &["rev-parse", "HEAD"]);
        let first = f.land().await;
        let out =
            f.g.land_apply(LandApply {
                request: LandRequest {
                    thread: "web".into(),
                    worktree: wt,
                    branch: "twr/web".into(),
                    ..f.request()
                },
                tip,
                base_tip: first.commit.clone(),
                card: CARD.into(),
            })
            .await
            .unwrap();
        let LandOutcome::Landed { done } = out else {
            panic!("{out:?}")
        };
        assert_eq!(done.previous, first.commit);
        assert_eq!(read(&f.repo, "b.txt"), "b\n");
        assert_eq!(read(&f.repo, "w.txt"), "w\n");
        assert_eq!(f.status(), "");
    }

    /// Never through a directory that is not the thread's own worktree of the repository.
    #[tokio::test]
    async fn only_the_threads_own_worktree_lands() {
        let f = fixture().await;
        f.commit("b.txt", "b\n");
        let other = init_repo(&f.root.join("other"));
        for worktree in [other, f.repo.clone()] {
            let e =
                f.g.land_plan(LandRequest {
                    worktree,
                    ..f.request()
                })
                .await
                .unwrap_err();
            assert!(format!("{e:#}").contains("not landing"), "{e:#}");
        }
    }
}
