// Landing in the real Electron app against a real Rust hub (docs/desktop.md › Verification):
// a fake thread with a worktree in a throwaway git repository, its commits made here. The
// card the hub raises shows what would land, nothing moves before the answer, `main` holds
// the commit after it, and work that conflicts by then is refused and goes to the thread.
//
// `TWR_LAND_SHOTS=<dir>` also saves the window at each step. `TWR_LAND_WINDOW=<width>x<height>`
// runs it in a window of that content size (a CI runner's screen makes one of about 1024x674).
import { floatTestWindow } from "./hyprland-window.mjs";
import { stopFixture } from "./fixture-cleanup.mjs";
import { _electron as electron, expect } from "@playwright/test";
import { spawn, execFileSync } from "node:child_process";
import {
  mkdtempSync,
  realpathSync,
  mkdirSync,
  writeFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";

if (process.env.TWR_DESKTOP_EXECUTABLE) {
  // The fake runtime and the user token need a debug hub, which a packaged build lacks.
  console.log(
    "SKIP: landing runs against the debug build only (TWR_DESKTOP_EXECUTABLE is set)",
  );
  process.exit(0);
}
const shots = process.env.TWR_LAND_SHOTS
  ? resolve(process.env.TWR_LAND_SHOTS)
  : undefined;
if (shots) mkdirSync(shots, { recursive: true });
const windowSize = process.env.TWR_LAND_WINDOW?.match(/^(\d+)x(\d+)$/);
if (process.env.TWR_LAND_WINDOW && !windowSize)
  throw new Error("TWR_LAND_WINDOW is <width>x<height>, such as 1024x674");

const home = realpathSync(mkdtempSync(join(tmpdir(), "twr-land-")));
const repo = join(home, "repo");
const git = (dir, ...args) =>
  execFileSync(
    "git",
    [
      "-C",
      dir,
      "-c",
      "user.name=Desktop Test",
      "-c",
      "user.email=desktop@example.invalid",
      ...args,
    ],
    { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
  ).trim();
const commit = (dir, file, text, message) => {
  writeFileSync(join(dir, file), text);
  git(dir, "add", "-A");
  git(dir, "commit", "-m", message);
  return git(dir, "rev-parse", "HEAD");
};
execFileSync("git", ["init", "-b", "main", repo], { stdio: "ignore" });
const first = commit(repo, "lib.rs", "pub fn f() {}\n", "Initial");
const main = () => git(repo, "rev-parse", "main");
writeFileSync(
  join(home, "config.toml"),
  `default_runtime = "fake"\n[projects.demo]\nrepo = ${JSON.stringify(repo)}\n[orchestrator]\nautostart = false\n[threads]\nidle_compaction = "off"\n[tui]\nsuggest = false\nsummaries = false\n`,
  { mode: 0o600 },
);
const tokenFile = join(home, "test-user.token");
writeFileSync(tokenFile, randomUUID(), { mode: 0o600 });
const bin = resolve("../target/debug");
const env = {
  ...process.env,
  TWR_HOME: home,
  TWR_TEST_USER_TOKEN_FILE: tokenFile,
  TWR_ENABLE_FAKE: "1",
  TWR_DESKTOP_TEST_AUTOMATION: "1",
  TWR_DESKTOP_BINARY_DIR: bin,
  TWR_DESKTOP_TEST_USER_DATA: join(home, "electron"),
  TWR_WORKSPACE: "default",
  TWR_AGENT_PROBE: "off",
  TWR_BOX_PROBE: "off",
  // Landing commits as whoever git says the user is.
  GIT_AUTHOR_NAME: "Desktop Test",
  GIT_AUTHOR_EMAIL: "desktop@example.invalid",
  GIT_COMMITTER_NAME: "Desktop Test",
  GIT_COMMITTER_EMAIL: "desktop@example.invalid",
  HOME: home,
  SHELL: "/bin/sh",
  XDG_CONFIG_HOME: join(home, "config"),
  XDG_CACHE_HOME: join(home, "cache"),
};
for (const name of ["ELECTRON_RUN_AS_NODE", "RUST_LOG", "VISUAL"])
  delete env[name];
const twr = (...args) =>
  execFileSync(join(bin, "twr"), args, {
    env,
    encoding: "utf8",
    stdio: "pipe",
  });
/** A turn of the thread: the hub reads its git state again when one ends. */
const turn = () => twr("send", "api", "done");
const thread = () =>
  JSON.parse(twr("thread", "list", "--json")).find((t) => t.name === "api");
async function until(check, message, ms = 30000) {
  const deadline = Date.now() + ms;
  for (;;) {
    const value = await check();
    if (value) return value;
    if (Date.now() > deadline) throw new Error(message);
    await new Promise((r) => setTimeout(r, 150));
  }
}

let application;
let applicationProcess;
let hubLog = "";
const errors = [];
const hub = spawn(join(bin, "twr"), ["hub"], {
  env,
  stdio: ["ignore", "ignore", "pipe"],
});
hub.stderr.on("data", (data) => (hubLog += data));
try {
  await until(() => {
    try {
      twr("info", "--json");
      return true;
    } catch {
      return false;
    }
  }, "The hub did not start");
  twr("thread", "new", "demo", "--name", "api");
  const worktree = await until(() => thread()?.worktree, "No worktree");
  assert.notEqual(realpathSync(worktree), repo, "The thread has a worktree");
  const work = commit(
    worktree,
    "retry.rs",
    "pub fn retry() {}\n",
    "Add retries",
  );
  turn();

  application = await electron.launch({
    args: ["."],
    cwd: resolve("."),
    env,
    timeout: 60000,
  });
  applicationProcess = application.process();
  await floatTestWindow(applicationProcess.pid);
  const page = await application.firstWindow();
  page.on("pageerror", (error) => errors.push(error.message));
  await page
    .locator(".connection-status")
    .filter({ hasText: "Hub connected" })
    .waitFor({ state: "attached", timeout: 30000 });
  if (windowSize)
    await application.evaluate(
      ({ BrowserWindow }, [width, height]) =>
        BrowserWindow.getAllWindows()[0].setContentSize(width, height),
      windowSize.slice(1).map(Number),
    );
  const shot = async (name) => {
    if (shots) await page.screenshot({ path: join(shots, `${name}.png`) });
  };

  const inspector = page.locator("#twr-inspector");
  await page.getByRole("button", { name: "Show sidebar", exact: true }).click();
  await page
    .locator(".thread-list .thread-item")
    .filter({ hasText: "api" })
    .locator(".thread-card-title")
    .click();
  // In a narrow window they lie over the conversation, and close for the card to show.
  const details = async () => {
    if (!(await inspector.isVisible()))
      await page
        .getByRole("button", { name: "Show thread details", exact: true })
        .click({ timeout: 5000 });
    await inspector.waitFor();
  };
  const ask = async () => {
    await details();
    await inspector
      .getByRole("button", { name: "Land on main…" })
      .first()
      .click({ timeout: 10000 });
  };
  const card = page
    .locator(".attention-card")
    .filter({ hasText: "Land api on main?" })
    .first();
  const answer = async (name) => {
    const options = card.locator(".attention-options");
    await options.scrollIntoViewIfNeeded();
    await card.locator('.attention-options[data-armed="true"]').waitFor();
    await card.getByRole("button", { name }).click();
  };

  // 1. The card carries the hub's own numbers, and asking moves nothing.
  await ask();
  await card.waitFor();
  await expect(card.locator(".land-counts")).toContainText("1 commit, 1 file");
  await expect(card.locator(".land-commits > li")).toHaveText(["Add retries"]);
  await shot("1-card");
  assert.equal(main(), first, "main waits for the answer");
  await answer(/Cancel$/);
  await card.waitFor({ state: "hidden" });
  assert.equal(main(), first, "Cancel lands nothing");
  console.log("PASS: the land card says what would land; Cancel lands nothing");

  // 2. Land moves main to the thread's commit, and the app says so.
  await ask();
  await card.waitFor();
  await answer(/Land$/);
  await until(() => main() === work, "main never got the commit");
  // Gone before step 3 looks for the next one.
  await card.waitFor({ state: "hidden" });
  await details();
  await expect(inspector).toContainText("landed on main");
  await shot("2-landed");
  assert.equal(
    git(repo, "status", "--porcelain"),
    "",
    "The checkout moved too",
  );
  console.log("PASS: Land puts the commit on main and the thread says so");

  // 3. Work that conflicts by the time it is answered is refused, for the thread to fix.
  commit(worktree, "lib.rs", "pub fn f() { retry() }\n", "Use retries");
  turn();
  await until(async () => {
    if (await card.isVisible()) return true;
    await ask().catch(() => {});
    // The app closes the details as the card comes. Asking again before then would open them
    // over it, and a covered card takes no answer.
    return card.waitFor({ timeout: 10000 }).then(
      () => true,
      () => false,
    );
  }, "No second card");
  const moved = commit(
    repo,
    "lib.rs",
    "pub fn f() { other() }\n",
    "Other work",
  );
  await answer(/Land$/);
  const refused = page.getByRole("dialog", { name: "api did not land" });
  await expect(refused).toContainText("lib.rs");
  await shot("3-refused");
  assert.equal(main(), moved, "A refusal leaves main alone");
  assert.equal(git(repo, "status", "--porcelain"), "", "And its checkout");
  await refused.getByRole("button", { name: "Send to thread" }).click();
  await expect(
    page.getByRole("textbox", { name: "Message api directly" }),
  ).toHaveValue(/lib\.rs/);
  console.log("PASS: a conflict is refused and goes into the thread's message");

  if (errors.length) throw new Error(errors.join("\n"));
  console.log("PASS: landing in the desktop app against a real hub");
} catch (error) {
  console.error("Failed:", error);
  console.error("Renderer errors:", errors);
  if (application) {
    mkdirSync("test-results", { recursive: true });
    const page = await application.firstWindow();
    await page
      .screenshot({ path: "test-results/land-failure.png" })
      .catch(() => {});
  }
  console.error("Hub log:", hubLog.slice(-4000));
  process.exitCode = 1;
} finally {
  if (application)
    await application.evaluate(({ app }) => app.exit(0)).catch(() => {});
  if (applicationProcess?.exitCode === null) applicationProcess.kill("SIGKILL");
  try {
    execFileSync(join(bin, "twr"), ["hub", "stop"], {
      env,
      stdio: "ignore",
      timeout: 15000,
    });
  } catch {
    hub.kill("SIGTERM");
  }
  if (hub.exitCode === null && hub.signalCode === null)
    await Promise.race([
      new Promise((resolve) => hub.once("exit", resolve)),
      new Promise((resolve) => setTimeout(resolve, 5000)),
    ]);
  stopFixture(join(bin, "twr"), env, { workspaces: [] });
  rmSync(home, {
    recursive: true,
    force: true,
    maxRetries: 20,
    retryDelay: 100,
  });
}
