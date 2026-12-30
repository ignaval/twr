import { _android, expect } from "@playwright/test";
import { stopFixture } from "../../scripts/fixture-cleanup.mjs";
import { spawn, execFileSync } from "node:child_process";
import { createServer, connect as connectTCP } from "node:net";
import { Transform } from "node:stream";
import {
  mkdtempSync,
  mkdirSync,
  writeFileSync,
  readFileSync,
  rmSync,
  existsSync,
  realpathSync,
  readdirSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createHash, randomUUID } from "node:crypto";
import assert from "node:assert/strict";
import { performanceAudit } from "../../scripts/performance.mjs";
import { terminalUIQA } from "./terminal-ui-qa.mjs";
import { captureMobileUI } from "./ui-captures.mjs";
import { multiHubQA } from "./multi-hub-qa.mjs";
import { systemPickerQA } from "./system-picker-qa.mjs";
import {
  closeHeaderActions,
  headerAction,
  shellAction,
} from "./native-actions.mjs";
import {
  adbTap,
  loopFixture,
  loopQA,
  loopReadOnlyQA,
  remoteLoopQA,
  surfacesQA,
} from "./loop-qa.mjs";
// TWR_SURFACES_QA_ONLY=1 skips the review-loop QA and runs only the shared surfaces' audit.
const surfacesOnly = process.env.TWR_SURFACES_QA_ONLY === "1";
const adb =
  process.env.TWR_ADB ||
  join(process.env.HOME, "Library/Android/sdk/platform-tools/adb");
const serial = process.env.TWR_ANDROID_SERIAL || "emulator-5554";
const adbPort = process.env.TWR_ADB_PORT;
const adbPrefix = adbPort ? ["-P", adbPort] : [];
const emulatorPort = serial.match(/^emulator-(\d+)$/)?.[1];
const transportSerial =
  adbPort && emulatorPort ? `127.0.0.1:${Number(emulatorPort) + 1}` : serial;
if (adbPort && transportSerial.includes(":"))
  execFileSync(adb, [...adbPrefix, "connect", transportSerial], {
    stdio: "ignore",
  });
const adbRun = (args, options = {}) =>
  execFileSync(adb, [...adbPrefix, "-s", transportSerial, ...args], {
    encoding: "utf8",
    ...options,
  });
const fixture = realpathSync(mkdtempSync(join(tmpdir(), "twr-mobile-")));
const repo = join(fixture, "repo");
mkdirSync(repo);
const plain = join(fixture, "plain");
mkdirSync(plain);
execFileSync("git", ["init", "-b", "main", repo], { stdio: "ignore" });
execFileSync(
  "git",
  [
    "-C",
    repo,
    "-c",
    "user.name=Mobile QA",
    "-c",
    "user.email=mobile@example.invalid",
    "commit",
    "--allow-empty",
    "-m",
    "Initial",
  ],
  { stdio: "ignore" },
);
const token = join(fixture, "test-user-token");
writeFileSync(token, randomUUID(), { mode: 0o600 });
writeFileSync(
  join(fixture, "config.toml"),
  `default_runtime = "fake"\n[projects.demo]\nrepo = ${JSON.stringify(repo)}\n[projects.plain]\nrepo = ${JSON.stringify(plain)}\n[orchestrator]\nruntime = "fake"\nautostart = false\naccess = "limited"\n[loops]\nreviewer = "codex/gpt-6.3-astra"\n[tui]\nsuggest = false\nsummaries = false\n`,
  { mode: 0o600 },
);
// A fake reviewer and loop templates, for the review-loop QA (loop-qa.mjs).
const loops = loopFixture(fixture);
const loopShots = process.env.TWR_LOOP_QA_SHOTS || "test-results/loops";
const env = {
  ...process.env,
  ...loops.env,
  TWR_HOME: fixture,
  HOME: fixture,
  TWR_TEST_USER_TOKEN_FILE: token,
  TWR_ENABLE_FAKE: "1",
  SHELL: "/bin/sh",
};
const bin = resolve("../target/debug");
let gateway;
let fixtureHub;
let device;
let devices = [];
let page;
let hubPid;
/**
 * Where a phone's tab bar went (docs/mobile.md: a phone has one screen). The ⋯ opens the
 * sidebar as a sheet with the header menu's actions at its top: `"Thread grid"`, `"Needs
 * you"` (these toggle: one already shown only closes the sheet), `"Settings"` (its footer)
 * or `"Chat"` (the current workspace's Orchestrator, Needs you closed). Returns false
 * where there is no ⋯ sheet (a tablet keeps the sidebar and the header menu).
 */
async function phoneGo(target) {
  const more = page.locator(".topbar-more");
  if (!(await more.isVisible())) return false;
  await more.click();
  const sheet = page.locator("#twr-sidebar");
  if (target === "Chat") {
    await sheet
      .locator(".workspace-entry.current .workspace-orchestrator")
      .click();
    const badge = page.locator('.topbar-badge[aria-pressed="true"]');
    if (await badge.isVisible()) await badge.click();
  } else if (target === "Settings") {
    await sheet.getByRole("button", { name: "Settings", exact: true }).click();
  } else if (target) {
    const action = sheet.locator(".sidebar-action").filter({ hasText: target });
    if ((await action.getAttribute("aria-pressed")) === "true")
      await page
        .getByRole("button", { name: "Hide sidebar", exact: true })
        .click();
    else await action.click();
  }
  return true;
}
/** A phone's ⌨ Type, where voice gives it the Talk row: the message box shows, as this
 * device's choice from then on. */
async function phoneTyping() {
  const type = page.locator(".phone-voice").getByRole("button", {
    name: "Type a message",
    exact: true,
  });
  if (await type.isVisible()) await type.click();
}
let hubPaused = false;
const port = 47321;
const gatewayPort = 47325;
let proxy;
let downstreamRate = 0;
let dropDownstream = false;
/** No route to the gateway: open sockets close and new ones are refused. */
let offline = false;
let legacyHealth = false;
let legacyHealthReplies = 0;
const proxySockets = new Set();
async function nativeConfirm() {
  const xmlPath = "/sdcard/twr-confirm-qa.xml";
  try {
    adbRun(["shell", "uiautomator", "dump", xmlPath]);
  } catch (error) {
    if (!String(error.stdout).includes("dumped to:")) throw error;
  }
  const xml = adbRun(["shell", "cat", xmlPath]);
  const positive = [...xml.matchAll(/<node\b[^>]*>/g)]
    .map((match) => match[0])
    .find((node) => node.includes('resource-id="android:id/button1"'));
  const bounds = positive
    ?.match(/bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/)
    ?.slice(1)
    .map(Number);
  assert(bounds, "Native confirmation must offer its positive button");
  adbRun([
    "shell",
    "input",
    "tap",
    String(Math.round((bounds[0] + bounds[2]) / 2)),
    String(Math.round((bounds[1] + bounds[3]) / 2)),
  ]);
  adbRun(["shell", "rm", "-f", xmlPath]);
}
/** The review-loop QA's view of this phone (loop-qa.mjs). */
function loopDriver() {
  return {
    platform: "android",
    evaluate: (source, arg) =>
      page.evaluate(`(${source})(${JSON.stringify(arg)})`),
    tap: (point) => adbTap(page, adbRun, point),
    shot(file) {
      const bytes = execFileSync(adb, [
        ...adbPrefix,
        "-s",
        transportSerial,
        "exec-out",
        "screencap",
        "-p",
      ]);
      const start = bytes.indexOf(Buffer.from([137, 80, 78, 71]));
      assert(start >= 0, "screencap must contain a PNG image");
      writeFileSync(file, bytes.subarray(start));
    },
    appearance: (mode) =>
      adbRun([
        "shell",
        "cmd",
        "uimode",
        "night",
        mode === "dark" ? "yes" : "no",
      ]),
    orientation(value) {
      adbRun([
        "shell",
        "settings",
        "put",
        "system",
        "accelerometer_rotation",
        "0",
      ]);
      adbRun([
        "shell",
        "settings",
        "put",
        "system",
        "user_rotation",
        value === "landscape" ? "1" : "0",
      ]);
    },
    textSize: (size) =>
      adbRun([
        "shell",
        "settings",
        "put",
        "system",
        "font_scale",
        size === "largest" ? "2.0" : "1",
      ]),
    /** The screen narrowed to `points` wide (a 360-point phone), or its own size (null). */
    width(points) {
      if (!points) {
        adbRun(["shell", "wm", "size", "reset"]);
        return;
      }
      const density = Number(
        adbRun(["shell", "wm", "density"]).match(/(\d+)\s*$/m)[1],
      );
      const physical = adbRun(["shell", "wm", "size"])
        .match(/Physical size: (\d+)x(\d+)/)
        .slice(1)
        .map(Number);
      const [, height] = [Math.min(...physical), Math.max(...physical)];
      adbRun([
        "shell",
        "wm",
        "size",
        `${Math.round((points * density) / 160)}x${height}`,
      ]);
    },
    offline(on) {
      offline = on;
      if (on) for (const socket of proxySockets) socket.destroy();
    },
    owner: ownerCall,
    // For loops on a remote box and ACP reviewers (loop-qa.mjs `remoteLoopQA`): the hub's
    // home, binaries and environment, and a restart on its config plus more.
    home: fixture,
    bin,
    env,
    restartHub: restartFixtureHub,
  };
}
let baseConfig;
/** Restarts the fixture's hub on its first config plus `extra`; the app reconnects
 * through the gateway, as after any hub restart. */
async function restartFixtureHub(extra = "") {
  baseConfig ??= readFileSync(join(fixture, "config.toml"), "utf8");
  if (fixtureHub.exitCode === null && fixtureHub.signalCode === null) {
    const stopped = new Promise((resolve) => fixtureHub.once("exit", resolve));
    fixtureHub.kill("SIGTERM");
    await stopped;
  }
  writeFileSync(join(fixture, "config.toml"), baseConfig + extra, {
    mode: 0o600,
  });
  const oldPid = hubPid;
  fixtureHub = spawn(join(bin, "twr"), ["hub"], {
    env,
    stdio: ["ignore", "ignore", "pipe"],
  });
  fixtureHub.stderr.on("data", (chunk) => (stderr += chunk));
  await expect
    .poll(
      () => {
        try {
          return JSON.parse(
            execFileSync(join(bin, "twr"), ["info", "--json"], {
              env,
              encoding: "utf8",
              timeout: 5000,
            }),
          ).pid;
        } catch {
          return oldPid;
        }
      },
      { timeout: 30000 },
    )
    .toBe(fixtureHub.pid);
  hubPid = fixtureHub.pid;
  await expect
    .poll(
      () =>
        page.evaluate(async () => {
          try {
            return (await window.twr.rpc("hub.info")).pid;
          } catch {
            return 0;
          }
        }),
      { timeout: 60000 },
    )
    .toBe(hubPid);
}
async function ownerCall(method, params) {
  const child = spawn(join(bin, "twr-desktop-bridge"), ["default"], {
    env,
    stdio: ["pipe", "pipe", "pipe"],
  });
  let buffer = "",
    error = "";
  let timer;
  try {
    return await new Promise((resolve, reject) => {
      timer = setTimeout(
        () => reject(new Error("Fixture owner call timed out: " + error)),
        30000,
      );
      child.stderr.on("data", (chunk) => (error += chunk));
      child.stdout.on("data", (chunk) => {
        buffer += chunk;
        let newline;
        while ((newline = buffer.indexOf("\n")) >= 0) {
          const response = JSON.parse(buffer.slice(0, newline));
          buffer = buffer.slice(newline + 1);
          if (response.id === 1) {
            if (response.error) reject(new Error(response.error));
            else resolve(response.result);
          }
        }
      });
      child.on("exit", () =>
        reject(new Error("Fixture owner exited: " + error)),
      );
      child.stdin.write(JSON.stringify({ id: 1, method, params }) + "\n");
    });
  } finally {
    clearTimeout(timer);
    child.kill();
  }
}

const cdp = 47322;
let stderr = "";
let stdout = "";
async function dismissKeyboard() {
  const dismiss = page.getByRole("button", {
    name: "Dismiss keyboard",
    exact: true,
  });
  if (await dismiss.isVisible()) await dismiss.click();
  else
    await page.evaluate(async () => {
      document.activeElement?.blur();
      await window.Capacitor.Plugins.Keyboard.hide();
    });
  await expect
    .poll(
      () =>
        page.evaluate(
          () => document.documentElement.dataset.keyboard !== "true",
        ),
      { timeout: 10000 },
    )
    .toBe(true);
}
/** Settings › Orchestrator's access level, from an admin device: Full asks first and
 * Cancel changes nothing; confirming applies it on the hub and in config.toml; Limited
 * applies without asking. Ends back on Chat at Limited. */
async function orchestratorAccessQA() {
  const config = () => readFileSync(join(fixture, "config.toml"), "utf8");
  const hubAccess = async () => (await ownerCall("orchestrator.show")).access;
  if (!(await phoneGo("Settings")))
    await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("tab", { name: "Agents", exact: true }).click();
  const group = page.getByRole("group", { name: "Orchestrator access" });
  await group.scrollIntoViewIfNeeded();
  const limited = group.getByRole("button", { name: "Limited", exact: true });
  const full = group.getByRole("button", { name: "Full", exact: true });
  await expect(limited).toHaveAttribute("aria-pressed", "true");
  await full.click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("Give the orchestrator full access?");
  await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(limited).toHaveAttribute("aria-pressed", "true");
  assert.equal(await hubAccess(), "limited");
  await full.click();
  await page
    .getByRole("dialog")
    .getByRole("button", { name: "Give full access", exact: true })
    .click();
  await expect(full).toHaveAttribute("aria-pressed", "true");
  await expect(
    page.locator(".orchestrator-access [role=status]"),
  ).toContainText("full access");
  assert.equal(await hubAccess(), "full");
  assert.match(config(), /^access = "full"$/m);
  await limited.click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(limited).toHaveAttribute("aria-pressed", "true");
  assert.equal(await hubAccess(), "limited");
  assert.match(config(), /^access = "limited"$/m);
  await phoneGo("Chat");
  console.log(
    "PASS: Settings › Orchestrator changes the access level live on the hub and in config.toml, and Full asks first",
  );
}

try {
  fixtureHub = spawn(join(bin, "twr"), ["hub"], { env, stdio: "ignore" });
  for (
    let attempt = 0;
    attempt < 150 && !existsSync(join(fixture, "hub.sock"));
    attempt++
  ) {
    assert(fixtureHub.exitCode === null, "Fixture hub must start");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  gateway = spawn(
    join(bin, "twr-mobile-gateway"),
    [
      "--development",
      "--pair",
      "--allow-admin",
      "--allow-terminal",
      "--binary-dir",
      bin,
      "--listen",
      `127.0.0.1:${gatewayPort}`,
    ],
    { env, stdio: ["ignore", "pipe", "pipe"] },
  );
  gateway.stdout.on("data", (d) => (stdout += d));
  gateway.stderr.on("data", (d) => (stderr += d));
  for (let i = 0; i < 150 && !stdout.includes("Pairing code"); i++) {
    assert(gateway.exitCode === null, stderr);
    await new Promise((r) => setTimeout(r, 200));
  }
  const code = stdout.match(/Pairing code[^:]+: ([\w-]+)/)?.[1];
  assert(code, "Gateway should provide a one-use pairing code: " + stderr);
  const forwardSocket = (socket, initial) => {
    const upstream = connectTCP(gatewayPort, "127.0.0.1");
    const throttle = new Transform({
      transform(chunk, _encoding, callback) {
        if (dropDownstream) {
          callback();
          return;
        }
        if (downstreamRate)
          setTimeout(
            () => callback(null, chunk),
            Math.ceil((chunk.length * 1000) / downstreamRate),
          );
        else callback(null, chunk);
      },
    });
    for (const current of [socket, upstream]) {
      proxySockets.add(current);
      current.on("error", () => {
        socket.destroy();
        upstream.destroy();
        throttle.destroy();
      });
      current.on("close", () => {
        proxySockets.delete(current);
        socket.destroy();
        upstream.destroy();
        throttle.destroy();
      });
    }
    if (initial) upstream.write(initial);
    socket.pipe(upstream);
    upstream.pipe(throttle).pipe(socket);
  };
  proxy = createServer((socket) => {
    if (offline) {
      socket.destroy();
      return;
    }
    if (!legacyHealth) {
      forwardSocket(socket);
      return;
    }
    socket.on("error", () => socket.destroy());
    socket.once("data", (first) => {
      if (first.toString("utf8").startsWith("GET /health ")) {
        legacyHealthReplies++;
        const body = JSON.stringify({ service: "twr-mobile", protocol: 1 });
        socket.end(
          "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: " +
            Buffer.byteLength(body) +
            "\r\n\r\n" +
            body,
        );
      } else forwardSocket(socket, first);
    });
  });
  await new Promise((resolve) => proxy.listen(port, "127.0.0.1", resolve));
  if (serial === "emulator-5556") {
    adbRun([
      "shell",
      "settings",
      "put",
      "system",
      "accelerometer_rotation",
      "0",
    ]);
    adbRun(["shell", "settings", "put", "system", "user_rotation", "0"]);
    adbRun(["shell", "cmd", "device_state", "state", "2"]);
  }
  adbRun([
    "install",
    "-r",
    "mobile/android/app/build/outputs/apk/debug/app-debug.apk",
  ]);
  adbRun(["reverse", `tcp:${port}`, `tcp:${port}`]);
  adbRun(["shell", "am", "force-stop", "tools.twr.mobile.dev"]);
  adbRun(["shell", "pm", "clear", "tools.twr.mobile.dev"]);
  adbRun(["shell", "am", "start", "-n", "tools.twr.mobile.dev/.MainActivity"]);
  devices = await _android.devices({
    omitDriverInstall: true,
    ...(adbPort ? { port: Number(adbPort) } : {}),
  });
  device = devices.find((d) => d.serial() === transportSerial);
  assert(device, "An Android emulator must be running");
  const webview = await device.webView({ pkg: "tools.twr.mobile.dev" });
  page = await webview.page();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.getByRole("button", { name: "Pair a hub", exact: true }).click();
  await page
    .getByLabel("Hub name", { exact: true })
    .fill(
      serial === "emulator-5556"
        ? "QA workstation with a deliberately long hub name"
        : "QA workstation",
    );
  await page
    .getByLabel("Hub address", { exact: true })
    .fill(`http://127.0.0.1:${port}`);
  await page.getByLabel("Pairing code", { exact: true }).fill(code);
  await page.getByLabel("This device", { exact: true }).fill("Android QA");
  await dismissKeyboard();
  assert(
    await page.locator(".pair-form").evaluate((form) => form.checkValidity()),
    "Pairing fields must be valid before native submission",
  );
  await page
    .getByRole("button", { name: "Pair and connect", exact: true })
    .click();
  await expect
    .poll(
      () =>
        page.evaluate(async () => {
          try {
            return (await window.twr.rpc("hub.info")).identity;
          } catch {
            return "";
          }
        }),
      { timeout: 30000 },
    )
    .toMatch(/^user:device:/);
  hubPid = (await page.evaluate(() => window.twr.rpc("hub.info"))).pid;
  const metadata = await page.evaluate(() =>
    window.Capacitor.Plugins.TwrTransport.listHubs(),
  );
  assert(
    !JSON.stringify(metadata).includes('"token"'),
    "Credentials must not cross the JS bridge",
  );
  console.log(
    "PASS: native Android pairing, KeyStore storage, authenticated remote hub and shared UI",
  );
  await page.evaluate(() =>
    window.twr.rpc("thread.new", {
      project: "demo",
      name: "android-worker",
      runtime: "fake",
    }),
  );
  await dismissKeyboard();
  // A phone starts on its Talk row (voice is its default input): ⌨ Type shows the message
  // box, and the device keeps that choice for the rest of the run.
  if (await page.locator(".phone-voice [data-voice-talk]").isVisible()) {
    await expect(page.locator(".composer")).toBeHidden();
    await phoneTyping();
    await expect(page.locator(".composer textarea")).toBeVisible();
    // Typing, the voice dock is in the message box: push to talk beside Send, and the way
    // back to the Talk row among its tools.
    await expect(
      page.locator(".composer .composer-actions [data-voice-push]"),
    ).toBeVisible();
    await expect(
      page.locator(".composer .composer-voice-tools .phone-voice-back"),
    ).toBeVisible();
    assert.equal(
      await page.evaluate(() => localStorage.getItem("twr.phone.input")),
      "type",
    );
    console.log("PASS: a phone's Talk row, and ⌨ Type shows the message box");
  }
  // A tablet: Ctrl G (the thread grid's own toggle).
  if (!(await phoneGo("Thread grid"))) await page.keyboard.press("Control+g");
  await page
    .locator(".thread-grid .thread-card")
    .filter({ hasText: "android-worker" })
    .click();
  await page
    .getByRole("button", { name: "Talk to this thread", exact: true })
    .click();
  let input = page.getByRole("textbox", {
    name: "Message android-worker directly",
    exact: true,
  });
  await input.fill("ANDROID_REMOTE_STREAM_OK");
  await page.evaluate(() => window.Capacitor.Plugins.Keyboard.show());
  await expect
    .poll(
      () => page.evaluate(() => document.documentElement.dataset.keyboard),
      { timeout: 15000 },
    )
    .toBe("true");
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const bottom = document
            .querySelector(".composer")
            .getBoundingClientRect().bottom;
          return Math.round((visualViewport?.height || innerHeight) - bottom);
        }),
      { timeout: 15000 },
    )
    .toBeLessThanOrEqual(24);
  const dock = await page.evaluate(() => ({
    viewport: visualViewport.height,
    composer: document.querySelector(".composer").getBoundingClientRect()
      .bottom,
    // The keyboard up: a phone's Talk row is put away, as the tab bar was.
    voice: document.querySelector(".phone-voice")
      ? getComputedStyle(document.querySelector(".phone-voice")).display
      : "none",
  }));
  assert(
    dock.composer <= dock.viewport + 1 && dock.voice === "none",
    JSON.stringify(dock),
  );
  const placeholderFits = await page
    .locator(".composer textarea")
    .evaluate((input) => {
      const style = getComputedStyle(input),
        context = document.createElement("canvas").getContext("2d");
      context.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
      return (
        input.placeholder === "Message…" &&
        context.measureText(input.placeholder).width <=
          input.clientWidth -
            parseFloat(style.paddingLeft) -
            parseFloat(style.paddingRight)
      );
    });
  assert(
    placeholderFits,
    "Mobile placeholder must fit without wrapping; destination remains in chip and accessible name",
  );
  const adjacentTargets = await page.evaluate(() => {
    const upload = document.querySelector(".attachment-button"),
      send = document.querySelector('button[aria-label="Send message"]');
    return [upload, send].map((element) => {
      const box = element.getBoundingClientRect(),
        hit = document.elementFromPoint(
          box.x + box.width / 2,
          box.y + box.height / 2,
        );
      return {
        label: element === send ? "Send" : "Upload",
        box: box.toJSON(),
        ownedHit: element.contains(hit),
        hit: hit?.getAttribute("aria-label") || hit?.tagName,
      };
    });
  });
  assert(
    adjacentTargets.every(
      (target) =>
        target.box.width >= 44 && target.box.height >= 44 && target.ownedHit,
    ),
    JSON.stringify(adjacentTargets),
  );
  console.log(
    "PASS: adjacent Upload and Send have separate reachable 44-point targets",
    JSON.stringify(adjacentTargets),
  );
  mkdirSync("test-results", { recursive: true });
  writeFileSync(
    `test-results/${serial === "emulator-5556" ? "android-fold" : "android-phone"}-keyboard.png`,
    (() => {
      const display = adbRun([
        "shell",
        "dumpsys",
        "SurfaceFlinger",
        "--display-id",
      ]).match(/Display (\d+)/)?.[1];
      const bytes = execFileSync(adb, [
        ...adbPrefix,
        "-s",
        transportSerial,
        "exec-out",
        "screencap",
        "-p",
        ...(display ? ["-d", display] : []),
      ]);
      const start = bytes.indexOf(
        Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
      );
      assert(start >= 0, "Native screencap must contain a PNG");
      return bytes.subarray(start);
    })(),
  );
  console.log(
    "PASS: keyboard hides the Talk row and composer docks above native IME without an empty band",
    dock,
  );
  await page.getByRole("button", { name: "Send message", exact: true }).click();
  await page
    .locator(".block-assistant")
    .getByText("ANDROID_REMOTE_STREAM_OK", { exact: true })
    .waitFor();
  if (process.env.TWR_UI_CAPTURES === "1")
    await captureMobileUI(page, {
      label: serial === "emulator-5556" ? "android-fold" : "android-phone",
      thread: "android-worker",
    });
  const identity = (await page.evaluate(() => window.twr.rpc("hub.info")))
    .identity;
  assert(identity.startsWith("user:device:"));
  console.log(
    "PASS: device audit identity, direct destination and remote transcript streaming",
  );
  await page.getByLabel("Upload files", { exact: true }).setInputFiles({
    name: "qa-attachment.txt",
    mimeType: "text/plain",
    buffer: Buffer.from("ANDROID_FILE_UPLOAD_OK"),
  });
  // The file is a chip on the message box, never its path in the draft.
  const chip = page
    .locator(".composer .attachment-chip")
    .filter({ hasText: "qa-attachment.txt" });
  await expect(chip).toHaveAttribute("data-phase", "ready", { timeout: 20000 });
  assert.equal(await input.inputValue(), "");
  const thread = await page.evaluate(() =>
    window.twr.rpc("thread.get", { thread: "android-worker" }),
  );
  const uploads = join(thread.worktree, ".twr-uploads");
  const uploaded = readdirSync(uploads, { recursive: true })
    .map(String)
    .filter((path) => path.endsWith("qa-attachment.txt"));
  assert.equal(uploaded.length, 1);
  assert.equal(
    readFileSync(join(uploads, uploaded[0]), "utf8"),
    "ANDROID_FILE_UPLOAD_OK",
  );
  assert(
    !execFileSync("git", ["-C", thread.worktree, "status", "--porcelain"], {
      encoding: "utf8",
    }).includes(".twr-uploads"),
  );
  await chip.locator(".attachment-remove").click();
  await expect(chip).toHaveCount(0);
  console.log(
    "PASS: native file picker upload, checksum, working-directory placement and git exclusion",
  );
  const cancelRecovery = await page.evaluate(async () => {
    let resume;
    let rejected = false;
    try {
      await window.twr.uploadFile(
        new File(["BEGIN_REJECTED_QA"], "begin-rejected.txt", {
          type: "text/plain",
        }),
        "missing-qa-thread",
        {
          onProgress: (progress) => {
            if (progress.resume) resume = progress.resume;
          },
        },
      );
    } catch {
      rejected = true;
    }
    if (!rejected || !resume)
      throw new Error(
        "Rejected begin must retain upload identity for cancellation",
      );
    const rejectedBegin = await window.twr.cancelUpload(resume);
    const worker = await window.twr.rpc("thread.get", {
      thread: "android-worker",
    });
    const missingMetadata = await window.twr.cancelUpload({
      ...resume,
      id: crypto.randomUUID(),
      thread: worker.id,
    });
    return { rejectedBegin, missingMetadata };
  });
  assert.equal(cancelRecovery.rejectedBegin.cancelled, true);
  assert.equal(cancelRecovery.missingMetadata.cancelled, true);
  console.log(
    "PASS: rejected upload begin and missing gateway metadata cancel without a stuck attachment",
    JSON.stringify(cancelRecovery),
  );
  const plainUpload = await page.evaluate(async () => {
    await window.twr.rpc("thread.new", {
      project: "plain",
      name: "plain-worker",
      runtime: "fake",
    });
    const uploaded = await window.twr.uploadFile(
      new File(["PLAIN_UPLOAD_OK"], "plain.txt"),
      "plain-worker",
    );
    try {
      await window.Capacitor.Plugins.TwrTransport.send({
        message: "界".repeat(750000),
      });
      throw new Error("Oversized native request was accepted");
    } catch (error) {
      if (error.code !== "REQUEST_TOO_LARGE") throw error;
    }
    await window.twr.rpc("hub.info");
    return uploaded.path;
  });
  assert.equal(readFileSync(plainUpload, "utf8"), "PLAIN_UPLOAD_OK");
  console.log(
    "PASS: non-git uploads and native UTF-8 size errors preserve the connection",
  );
  if (process.env.TWR_SYSTEM_PICKER_QA === "1") {
    const next = await systemPickerQA({
      page,
      devices,
      adbRun,
      fixture,
      serial,
      adbPort,
      transportSerial,
    });
    page = next.page;
    devices = next.devices;
    device = next.device;
    input = page.getByRole("textbox", {
      name: "Message android-worker directly",
      exact: true,
    });
    await input.fill("");
    page.on("pageerror", (e) => errors.push(e.message));
  }
  if (serial === "emulator-5556") {
    const assertFoldComposer = async (stage) => {
      await page.evaluate(async () => {
        await new Promise(requestAnimationFrame);
        await new Promise(requestAnimationFrame);
        const finite = document
          .getAnimations()
          .filter(
            (animation) =>
              animation.playState === "running" &&
              animation.effect &&
              Number.isFinite(animation.effect.getComputedTiming().endTime),
          );
        let timer;
        try {
          await Promise.race([
            Promise.all(
              finite.map((animation) => animation.finished.catch(() => {})),
            ),
            new Promise((_, reject) => {
              timer = setTimeout(
                () =>
                  reject(new Error("Finite fold UI animation did not settle")),
                5000,
              );
            }),
          ]);
        } finally {
          clearTimeout(timer);
        }
        await new Promise(requestAnimationFrame);
        await new Promise(requestAnimationFrame);
      });
      let proof;
      await expect
        .poll(
          async () => {
            proof = await page.evaluate(() => {
              const viewport = visualViewport,
                root = document.getElementById("root").getBoundingClientRect(),
                button = document.querySelector(
                  'button[aria-label="Send message"]',
                ),
                send = button.getBoundingClientRect(),
                voice = document.querySelector(".phone-voice");
              const limit = Math.min(
                innerHeight,
                viewport?.height || innerHeight,
                voice?.getClientRects().length
                  ? voice.getBoundingClientRect().top
                  : Infinity,
              );
              const hit = document.elementFromPoint(
                send.x + send.width / 2,
                send.y + send.height / 2,
              );
              const checks = {
                unitScale: viewport?.scale === 1,
                zeroOffsets:
                  viewport?.offsetLeft === 0 && viewport?.offsetTop === 0,
                rootPositive: root.width >= 44 && root.height >= 160,
                width44: send.width >= 44,
                height44: send.height >= 44,
                insideViewport:
                  send.left >= 0 &&
                  send.top >= 0 &&
                  send.right <= innerWidth + 1 &&
                  send.bottom <= limit + 1,
                ownsHit: button.contains(hit),
              };
              return {
                pass: Object.values(checks).every(Boolean),
                checks,
                viewport: {
                  width: innerWidth,
                  height: innerHeight,
                  visualHeight: viewport?.height,
                  scale: viewport?.scale,
                  offsetLeft: viewport?.offsetLeft,
                  offsetTop: viewport?.offsetTop,
                },
                root: root.toJSON(),
                send: send.toJSON(),
                voice: voice?.getBoundingClientRect().toJSON(),
                limit,
                hit: hit
                  ? { tag: hit.tagName, aria: hit.getAttribute("aria-label") }
                  : null,
                fold: document.documentElement.dataset.fold,
              };
            });
            return proof.pass;
          },
          {
            timeout: 15000,
            message: `Send must remain reachable after ${stage}`,
          },
        )
        .toBe(true);
      console.log(`PASS: fold composer ${stage}`, JSON.stringify(proof));
      await page.screenshot({
        path: `test-results/android-fold-${stage}-webview.png`,
      });
    };
    await input.fill("FOLD_TRANSITION_DRAFT");
    await page.evaluate(() => window.Capacitor.Plugins.Keyboard.hide());
    const width = await page.evaluate(() => innerWidth);
    adbRun(["shell", "cmd", "device_state", "state", "0"]);
    await expect
      .poll(() => page.evaluate(() => innerWidth), { timeout: 15000 })
      .not.toBe(width);
    assert.equal(await input.inputValue(), "FOLD_TRANSITION_DRAFT");
    await assertFoldComposer("cover");
    adbRun(["shell", "cmd", "device_state", "state", "2"]);
    await expect
      .poll(() => page.evaluate(() => innerWidth), { timeout: 15000 })
      .toBe(width);
    assert.equal(await input.inputValue(), "FOLD_TRANSITION_DRAFT");
    await assertFoldComposer("flat");
    adbRun(["shell", "cmd", "device_state", "state", "1"]);
    await expect
      .poll(
        () =>
          page
            .evaluate(() => window.Capacitor.Plugins.TwrLayout.current())
            .then((p) => p.state),
        { timeout: 15000 },
      )
      .toBe("half-opened");
    await expect
      .poll(() => page.evaluate(() => document.documentElement.dataset.fold))
      .toBe("vertical");
    assert.equal(await input.inputValue(), "FOLD_TRANSITION_DRAFT");
    await assertFoldComposer("book");
    const foldDialog = async (orientation) => {
      // New thread is in the header's ⋯ (a menu here, a sheet on a phone).
      await (await headerAction(page, "New thread")).click();
      const dialog = page.getByRole("dialog", {
        name: "New thread",
        exact: true,
      });
      await dialog.waitFor();
      const geometry = await dialog.evaluate((element) => {
        const box = element.getBoundingClientRect();
        const style = getComputedStyle(document.documentElement);
        return {
          x: box.x,
          y: box.y,
          bottom: box.bottom,
          left: parseFloat(style.getPropertyValue("--fold-left")),
          top: parseFloat(style.getPropertyValue("--fold-top")),
          width: parseFloat(style.getPropertyValue("--hinge-width")),
          height: parseFloat(style.getPropertyValue("--hinge-height")),
        };
      });
      if (orientation === "vertical")
        assert(
          geometry.x >= geometry.left + geometry.width - 1,
          JSON.stringify(geometry),
        );
      else
        assert(
          geometry.y >= geometry.top + geometry.height - 1 ||
            geometry.bottom <= geometry.top + 1,
          JSON.stringify(geometry),
        );
      await dialog
        .getByRole("button", { name: "Close dialog", exact: true })
        .click();
      await page.evaluate(() => window.Capacitor.Plugins.Keyboard.hide());
    };
    await foldDialog("vertical");
    const header = await page.locator(".topbar").evaluate((element) => {
      const left = element
        .querySelector(".topbar-left")
        .getBoundingClientRect();
      const actions = element
        .querySelector(".topbar-actions")
        .getBoundingClientRect();
      const header = element.getBoundingClientRect();
      return {
        leftRight: left.right,
        actionsLeft: actions.left,
        actionsRight: actions.right,
        headerRight: header.right,
        hubLeft: document
          .querySelector(".mobile-hub-switch")
          .getBoundingClientRect().left,
        hubRight: document
          .querySelector(".mobile-hub-switch")
          .getBoundingClientRect().right,
      };
    });
    assert(
      header.leftRight <= header.hubLeft + 1 &&
        header.hubRight <= header.actionsLeft + 1 &&
        header.actionsRight <= header.headerRight + 1,
      JSON.stringify(header),
    );

    adbRun([
      "shell",
      "settings",
      "put",
      "system",
      "accelerometer_rotation",
      "0",
    ]);
    adbRun(["shell", "settings", "put", "system", "user_rotation", "1"]);
    await expect
      .poll(
        () =>
          page
            .evaluate(() => window.Capacitor.Plugins.TwrLayout.current())
            .then((p) => p.orientation),
        { timeout: 15000 },
      )
      .toBe("horizontal");
    assert.equal(await input.inputValue(), "FOLD_TRANSITION_DRAFT");
    const foldGeometry = await page.evaluate(() => {
      const composer = document
        .querySelector(".composer")
        .getBoundingClientRect();
      const top = parseFloat(
        getComputedStyle(document.documentElement).getPropertyValue(
          "--hinge-top",
        ),
      );
      const height = parseFloat(
        getComputedStyle(document.documentElement).getPropertyValue(
          "--hinge-height",
        ),
      );
      return { composerTop: composer.top, foldBottom: top + height };
    });
    assert(
      foldGeometry.composerTop >= foldGeometry.foldBottom - 2,
      JSON.stringify(foldGeometry),
    );
    await assertFoldComposer("tabletop");
    await foldDialog("horizontal");
    if (!(await phoneGo("Chat")))
      await page.evaluate(() => {
        const chat = [
          ...document.querySelectorAll(
            ".workspace-entry.current .workspace-orchestrator",
          ),
        ].find((e) => e.getClientRects().length);
        chat?.click();
      });
    await page.locator(".composer textarea").waitFor();
    await (await shellAction(page)).click();
    await page
      .locator(".terminal-session")
      .filter({ visible: true })
      .locator(".xterm-helper-textarea")
      .waitFor({ state: "attached" });
    // The new terminal focuses in a RAF. Dismiss only after that commit,
    // then verify the lower pane has returned before checking hinge bounds.
    await page.evaluate(
      () =>
        new Promise((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(resolve)),
        ),
    );
    await page.waitForTimeout(150);
    await dismissKeyboard();
    await expect
      .poll(
        () =>
          page.evaluate(() => {
            const style = getComputedStyle(document.documentElement);
            const bottom =
              parseFloat(style.getPropertyValue("--fold-top")) +
              parseFloat(style.getPropertyValue("--hinge-height"));
            return (
              document.documentElement.dataset.keyboard !== "true" &&
              visualViewport.height - bottom >= 160
            );
          }),
        { timeout: 10000 },
      )
      .toBe(true);
    await expect
      .poll(() => page.evaluate(() => document.documentElement.dataset.fold))
      .toBe("horizontal");
    const terminalGeometry = await page
      .locator(".terminal-dock")
      .evaluate((element) => {
        const box = element.getBoundingClientRect();
        const style = getComputedStyle(document.documentElement);
        return {
          top: box.top,
          foldBottom:
            parseFloat(style.getPropertyValue("--fold-top")) +
            parseFloat(style.getPropertyValue("--hinge-height")),
          keysBottom: element
            .querySelector(".terminal-accessory")
            .getBoundingClientRect().bottom,
          viewport: visualViewport?.height || innerHeight,
        };
      });
    assert(
      terminalGeometry.top >= terminalGeometry.foldBottom - 1,
      JSON.stringify(terminalGeometry),
    );
    assert(
      terminalGeometry.keysBottom <= terminalGeometry.viewport + 1,
      JSON.stringify(terminalGeometry),
    );
    await page
      .locator('.terminal-tab.active button[aria-label^="Close "]')
      .click();
    await page
      .getByRole("dialog", { name: "Close terminal?", exact: true })
      .getByRole("button", { name: /^(Close terminal|Remove tab)$/ })
      .click();
    await expect(page.locator(".terminal-session")).toHaveCount(0);
    console.log(
      "PASS: book/tabletop dialogs and terminal controls stay clear of the fold",
    );
    adbRun(["shell", "settings", "put", "system", "user_rotation", "0"]);
    adbRun(["shell", "cmd", "device_state", "state", "2"]);
    await expect
      .poll(() => page.evaluate(() => innerWidth), { timeout: 15000 })
      .toBe(width);
    await expect
      .poll(() => page.evaluate(() => document.documentElement.dataset.fold))
      .toBe("none");
    await page.evaluate(() => window.Capacitor.Plugins.Keyboard.hide());
    adbRun(["shell", "settings", "put", "system", "user_rotation", "1"]);
    await expect
      .poll(() => page.evaluate(() => innerWidth), { timeout: 15000 })
      .not.toBe(width);
    const fullHeight = await page.evaluate(() => visualViewport.height);
    await input.click();
    await expect
      .poll(() => page.evaluate(() => visualViewport.height), {
        timeout: 15000,
      })
      .toBeLessThan(fullHeight - 100);
    const flatLayout = await page.evaluate(async () => ({
      native: await window.Capacitor.Plugins.TwrLayout.current(),
      viewport: visualViewport.height,
      usable: parseFloat(
        document.documentElement.style.getPropertyValue("--viewport-height"),
      ),
    }));
    assert(
      flatLayout.native.state !== "half-opened" &&
        !flatLayout.native.separating,
      JSON.stringify(flatLayout),
    );
    assert(
      Math.abs(flatLayout.usable - flatLayout.viewport) < 1,
      "A flat screen must retain its full keyboard-visible height: " +
        JSON.stringify(flatLayout),
    );
    await page.evaluate(() => window.Capacitor.Plugins.Keyboard.hide());
    adbRun(["shell", "settings", "put", "system", "user_rotation", "0"]);
    await expect
      .poll(() => page.evaluate(() => innerWidth), { timeout: 15000 })
      .toBe(width);
    await assertFoldComposer("restored-flat");
    await input.fill("");
    console.log(
      "PASS: flat landscape display retains all usable height while the keyboard is open",
    );
    console.log(
      "PASS: folded cover screen, unfolded book and half-open hinge transitions preserve drafts",
    );
  }
  await page.evaluate(() =>
    window.twr.rpc("thread.send", {
      thread: "android-worker",
      prompt:
        "!ask Continue Android QA?|Proceed|Wait\nANDROID_QUESTION_ANSWERED",
    }),
  );
  await dismissKeyboard();
  // A phone: the header's Needs you badge; a tablet: the attention dock, expanded.
  const needsBadge = page.locator(".topbar-badge");
  if (await needsBadge.isVisible()) await needsBadge.click();
  else
    await page
      .getByRole("button", { name: "Show all requests", exact: true })
      .click();
  const question = page
    .locator(".attention-card")
    .filter({ hasText: "Continue Android QA?" });
  await question.getByRole("button", { name: /Proceed/ }).click();
  await question.waitFor({ state: "hidden" });
  const commandIds = await page.evaluate(async () =>
    (await window.twr.catalog()).map((command) => command.id).sort(),
  );
  const expectedCatalogIds = JSON.parse(
    readFileSync(new URL("../catalog.json", import.meta.url), "utf8"),
  )
    .map((command) => command.id)
    .sort();
  assert.deepEqual(commandIds, expectedCatalogIds);
  console.log(
    "PASS: mobile attention response and complete shared CLI catalog",
  );
  if (await phoneGo()) {
    // The ⋯ sheet lists the workspace's threads too.
    await page
      .locator("#twr-sidebar .thread-list .thread-card")
      .filter({ hasText: "android-worker" })
      .click();
    await page
      .getByRole("button", { name: "Talk to this thread", exact: true })
      .click();
  } else {
    const show = page.getByRole("button", {
      name: "Show sidebar",
      exact: true,
    });
    if (await show.isVisible()) await show.click();
    await page
      .locator(".thread-list .thread-card")
      .filter({ hasText: "android-worker" })
      .click();
    await page
      .getByRole("button", { name: "Talk to this thread", exact: true })
      .click();
  }
  await page.locator(".composer textarea").waitFor({ state: "attached" });
  const terminal = await page.evaluate(() =>
    window.twr.terminalOpen({ shell: true, title: "Android shell" }),
  );
  await page.evaluate(
    (id) => window.twr.terminalWrite(id, "printf 'ANDROID_REMOTE_PTY_OK\\n'\r"),
    terminal.id,
  );
  await expect
    .poll(
      () =>
        page
          .evaluate((id) => window.twr.terminalRead(id), terminal.id)
          .then((r) => r.data),
      { timeout: 10000 },
    )
    .toContain("ANDROID_REMOTE_PTY_OK");
  await page.evaluate((id) => {
    window.__qaTerminal = id;
  }, terminal.id);
  await (await shellAction(page)).click();
  const offlineTerminal = page
    .locator(".terminal-session")
    .filter({ visible: true });
  const offlineId = await offlineTerminal.getAttribute("data-session-id");
  const typography = await page.evaluate(
    "(async()=>{" +
      readFileSync(
        new URL("./connected-typography.js", import.meta.url),
        "utf8",
      ) +
      "})()",
  );
  assert.equal(typography.pass, true);
  console.log(
    "PASS: connected large-text terminal tabs, collapsed dock and composer",
    JSON.stringify(typography),
  );
  await page.evaluate(
    (id) =>
      window.twr.terminalWrite(
        id,
        "printf '\\nOFFLINE_%s\\n' STARTED; sleep 3; printf '\\nOFFLINE_%s\\n' FINAL_OUTPUT; exit\r",
      ),
    offlineId,
  );
  await expect
    .poll(
      () =>
        page
          .evaluate((id) => window.twr.terminalRead(id), offlineId)
          .then((r) => r.data),
      { timeout: 10000 },
    )
    .toContain("OFFLINE_STARTED");
  // A lost socket must reconnect on foregrounding without losing its PTY.
  await page.evaluate(() => window.Capacitor.Plugins.TwrTransport.disconnect());
  adbRun(["shell", "input", "keyevent", "KEYCODE_HOME"]);
  await new Promise((resolve) => setTimeout(resolve, 4000));
  adbRun(["shell", "am", "start", "-n", "tools.twr.mobile.dev/.MainActivity"]);
  await expect
    .poll(
      () =>
        page.evaluate(async () => {
          try {
            return (await window.twr.terminalRead(window.__qaTerminal)).data;
          } catch {
            return "";
          }
        }),
      { timeout: 30000 },
    )
    .toContain("ANDROID_REMOTE_PTY_OK");
  console.log(
    "PASS: foreground reconnect retains the remote terminal and history",
  );
  const restoredTerminal = page.locator(
    `.terminal-session[data-session-id="${offlineId}"]`,
  );
  await expect(restoredTerminal.locator(".xterm-rows")).toContainText(
    "OFFLINE_FINAL_OUTPUT",
    { timeout: 15000 },
  );
  await expect(restoredTerminal).toHaveAttribute("aria-label", /exited/);
  console.log(
    "PASS: terminal UI restores final output and exit status produced offline",
  );
  await page
    .locator('.terminal-tab.active button[aria-label^="Close "]')
    .click();
  await page
    .getByRole("dialog", { name: "Close terminal?", exact: true })
    .getByRole("button", { name: /^(Close terminal|Remove tab)$/ })
    .click();
  await page.evaluate((id) => {
    const command =
      "printf 'ORDER_%s\\n' '0123456789abcdefghijklmnopqrstuvwxyz'\r";
    for (const char of command) window.twr.terminalWrite(id, char);
  }, terminal.id);
  await expect
    .poll(
      () =>
        page
          .evaluate((id) => window.twr.terminalRead(id), terminal.id)
          .then((r) => r.data),
      { timeout: 15000 },
    )
    .toContain("ORDER_0123456789abcdefghijklmnopqrstuvwxyz");
  await page.evaluate(() => {
    window.__qaDrops = 0;
    window.__qaDropListener = window.twr.onEvent((e) => {
      if (e.type === "connection" && !e.connected) window.__qaDrops++;
    });
  });
  await page.evaluate(
    (id) =>
      window.twr.terminalWrite(
        id,
        "head -c 3145728 /dev/zero | tr '\\000' x; printf '\\nHEAVY_PTY_FINISHED\\n'\r",
      ),
    terminal.id,
  );
  await expect
    .poll(
      () =>
        page
          .evaluate((id) => window.twr.terminalRead(id), terminal.id)
          .then(
            (r) =>
              r.data.endsWith("HEAVY_PTY_FINISHED\r\n") ||
              r.data.includes("HEAVY_PTY_FINISHED\r\n"),
          ),
      { timeout: 30000 },
    )
    .toBe(true);
  assert.equal(
    await page.evaluate(() => {
      window.__qaDropListener();
      return window.__qaDrops;
    }),
    0,
  );
  console.log(
    "PASS: ordered keystrokes and 3 MiB terminal output without a full reconnect",
  );
  await page
    .locator('.terminal-tab.active button[aria-label^="Close "]')
    .click();
  await page
    .getByRole("dialog", { name: "Close terminal?", exact: true })
    .getByRole("button", { name: /^(Close terminal|Remove tab)$/ })
    .click();
  console.log("PASS: Android to remote native PTY input and output");
  await terminalUIQA(page);
  const pickedDirectory = page.evaluate(() => window.twr.pickDirectory());
  const directoryDialog = page.getByRole("dialog", {
    name: "Directory on your hub",
    exact: true,
  });
  await directoryDialog
    .getByLabel("Absolute directory", { exact: true })
    .fill(repo);
  await directoryDialog
    .getByRole("button", { name: "Browse", exact: true })
    .click();
  await directoryDialog
    .getByRole("button", { name: "Use directory", exact: true })
    .click();
  assert.equal(await pickedDirectory, realpathSync(repo));
  console.log("PASS: remote directory browsing and explicit folder selection");

  const recoveryParams = {
    project: "demo",
    name: "recovered-once",
    runtime: "fake",
  };
  const canonical = (value) =>
    Array.isArray(value)
      ? value.map(canonical)
      : value && typeof value === "object"
        ? Object.fromEntries(
            Object.keys(value)
              .sort()
              .map((key) => [key, canonical(value[key])]),
          )
        : value;
  const recoveryHash = createHash("sha256")
    .update(
      JSON.stringify(
        canonical([
          "default",
          "rpc",
          { method: "thread.new", params: recoveryParams },
        ]),
      ),
    )
    .digest("hex");
  process.kill(hubPid, "SIGSTOP");
  hubPaused = true;
  await page.evaluate((params) => {
    window.__qaRecovered = undefined;
    void window.twr.rpc("thread.new", params).then(
      (result) => (window.__qaRecovered = { result }),
      (error) => (window.__qaRecovered = { error: String(error) }),
    );
  }, recoveryParams);
  const receipts = join(fixture, "data", "mobile", "requests");
  await expect
    .poll(() =>
      readdirSync(receipts).some((name) => {
        try {
          return (
            JSON.parse(readFileSync(join(receipts, name), "utf8")).hash ===
            recoveryHash
          );
        } catch {
          return false;
        }
      }),
    )
    .toBe(true);
  await page.evaluate(() => window.Capacitor.Plugins.TwrTransport.disconnect());
  adbRun(["shell", "input", "keyevent", "KEYCODE_HOME"]);
  process.kill(hubPid, "SIGCONT");
  hubPaused = false;
  adbRun(["shell", "am", "start", "-n", "tools.twr.mobile.dev/.MainActivity"]);
  await expect
    .poll(() => page.evaluate(() => window.__qaRecovered), { timeout: 30000 })
    .toBeTruthy();
  const recovered = await page.evaluate(() => window.__qaRecovered);
  assert(!recovered.error, JSON.stringify(recovered));
  assert.equal(
    (await page.evaluate(() => window.twr.rpc("thread.list"))).filter(
      (t) => t.name === "recovered-once",
    ).length,
    1,
  );
  console.log(
    "PASS: a mutation accepted before disconnect recovers its original reply and executes once",
  );
  const duplicate = await page.evaluate(async () => {
    const id = crypto.randomUUID();
    const message = JSON.stringify({
      id,
      method: "rpc",
      params: {
        method: "thread.new",
        params: { project: "demo", name: "receipt-once", runtime: "fake" },
      },
    });
    async function call() {
      return new Promise(async (resolve, reject) => {
        const timer = setTimeout(
          () => reject(new Error("Receipt response timed out")),
          10000,
        );
        const handle = await window.Capacitor.Plugins.TwrTransport.addListener(
          "message",
          ({ message: reply }) => {
            if (reply.id === id) {
              clearTimeout(timer);
              void handle.remove();
              resolve(reply);
            }
          },
        );
        await window.Capacitor.Plugins.TwrTransport.send({ message });
      });
    }
    return [await call(), await call()];
  });
  assert.deepEqual(duplicate[0], duplicate[1]);
  assert(!duplicate[0].error, JSON.stringify(duplicate[0]));
  console.log(
    "PASS: duplicate mutation ID replays the durable result without creating another thread",
  );
  await orchestratorAccessQA();
  if (serial === "emulator-5554") {
    adbRun([
      "shell",
      "pm",
      "grant",
      "tools.twr.mobile.dev",
      "android.permission.POST_NOTIFICATIONS",
    ]);
    await page.getByRole("button", { name: /^Remote hub settings:/ }).click();
    await page
      .getByRole("button", { name: "Test notification", exact: true })
      .click();
    await expect(
      page.getByRole("status").filter({ hasText: "Local notification sent." }),
    ).toBeVisible();
    await expect
      .poll(() =>
        page.evaluate(async () => {
          const result =
            await window.Capacitor.Plugins.LocalNotifications.getDeliveredNotifications();
          return result.notifications.some(
            (n) => n.title === "twr · local test",
          );
        }),
      )
      .toBe(true);
    adbRun(["shell", "cmd", "statusbar", "expand-notifications"]);
    let tapped = false;
    for (let attempt = 0; attempt < 10; attempt++) {
      adbRun(["shell", "uiautomator", "dump", "/sdcard/twr-qa-ui.xml"]);
      const xml = adbRun(["shell", "cat", "/sdcard/twr-qa-ui.xml"]);
      const node = [...xml.matchAll(/<node\b[^>]*>/g)]
        .map((m) => m[0])
        .find((n) => n.includes('text="twr · local test"'));
      const rect = node
        ?.match(/bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/)
        ?.slice(1)
        .map(Number);
      if (rect) {
        adbRun([
          "shell",
          "input",
          "tap",
          String(Math.round((rect[0] + rect[2]) / 2)),
          String(Math.round((rect[1] + rect[3]) / 2)),
        ]);
        tapped = true;
        break;
      }
    }
    assert(
      tapped,
      "Native notification must be visible in Android's system shade",
    );
    await expect(page.getByRole("dialog")).toHaveCount(0);
    // Needs you open: the ⋯ sheet's Needs you shows pressed (the header's badge only
    // while something waits).
    await expect(
      page
        .locator("#twr-sidebar .sidebar-action")
        .filter({ hasText: "Needs you" }),
    ).toHaveAttribute("aria-pressed", "true");
    console.log(
      "PASS: real Android system notification delivery and tap routing to Needs you",
    );
  }
  if (process.env.TWR_SLOW_LINK_QA === "1") {
    assert.equal(
      (await page.evaluate(() => window.twr.bootstrap())).transportFraming,
      true,
      "Native socket must negotiate chunked messages",
    );
    await page.evaluate(async () => {
      await window.twr.rpc("thread.new", {
        project: "demo",
        name: "slow-link",
        runtime: "fake",
      });
      await window.twr.rpc("thread.send", {
        thread: "slow-link",
        prompt: "!long 4194304",
      });
    });
    await expect
      .poll(
        () =>
          page.evaluate(async () => {
            let since;
            for (let page = 0; page < 10; page++) {
              const transcript = await window.twr.rpc("thread.transcript", {
                thread: "slow-link",
                limit: 500,
                ...(since !== undefined ? { since_seq: since } : {}),
              });
              const text = transcript.events.find(
                (event) =>
                  event.kind === "agent.text" &&
                  event.data?.text?.length === 4194304,
              );
              if (text) {
                window.__qaSlowSince = text.seq - 1;
                return true;
              }
              if (!transcript.more) return false;
              since = transcript.next;
            }
            return false;
          }),
        { timeout: 30000 },
      )
      .toBe(true);
    await page.evaluate(() => {
      window.__qaSlowDrops = 0;
      window.__qaSlowWatch = window.twr.onEvent((event) => {
        if (event.type === "connection" && !event.connected)
          window.__qaSlowDrops++;
      });
    });
    downstreamRate = 64 * 1024;
    const started = Date.now();
    try {
      await page.evaluate(() => {
        window.__qaSlowResult = undefined;
        void window.twr
          .rpc("thread.transcript", {
            thread: "slow-link",
            limit: 500,
            since_seq: window.__qaSlowSince,
          })
          .then(
            (transcript) =>
              (window.__qaSlowResult = {
                length: transcript.events.find(
                  (event) => event.kind === "agent.text",
                )?.data?.text?.length,
                drops: window.__qaSlowDrops,
              }),
            (error) =>
              (window.__qaSlowResult = {
                error: String(error),
                drops: window.__qaSlowDrops,
              }),
          );
      });
      await page.waitForTimeout(3000);
      adbRun(["shell", "input", "keyevent", "KEYCODE_HOME"]);
      await page.waitForTimeout(4000);
      adbRun([
        "shell",
        "am",
        "start",
        "-n",
        "tools.twr.mobile.dev/.MainActivity",
      ]);
      await expect
        .poll(() => page.evaluate(() => window.__qaSlowResult), {
          timeout: 180000,
        })
        .not.toBeUndefined();
      const result = await page.evaluate(() => window.__qaSlowResult);
      assert.equal(result.error, undefined);
      assert.equal(result.length, 4194304);
      assert.equal(result.drops, 0, "Slow transfer must not reconnect");
      assert(
        Date.now() - started > 45000,
        "Fixture must exceed the old idle deadline",
      );
    } finally {
      downstreamRate = 0;
      await page.evaluate(() => window.__qaSlowWatch());
    }
    console.log(
      "PASS: a 4 MiB transcript crosses a 64 KiB/s link and foreground resume without reconnecting",
    );
    await page.evaluate(() => {
      window.__qaNatDrops = 0;
      window.__qaNatWatch = window.twr.onEvent((event) => {
        if (event.type === "connection" && !event.connected)
          window.__qaNatDrops++;
      });
    });
    dropDownstream = true;
    try {
      await expect
        .poll(() => page.evaluate(() => window.__qaNatDrops), {
          timeout: 75000,
          intervals: [1000],
        })
        .toBeGreaterThan(0);
    } finally {
      dropDownstream = false;
    }
    await expect
      .poll(
        () =>
          page.evaluate(async () => {
            try {
              return (await window.twr.rpc("hub.info")).identity;
            } catch {
              return "";
            }
          }),
        { timeout: 60000 },
      )
      .toMatch(/^user:device:/);
    await page.evaluate(() => window.__qaNatWatch());
    console.log(
      "PASS: a silent downstream blackhole is detected and the client reconnects after recovery",
    );
  }
  if (process.env.TWR_PERF === "1") {
    await performanceAudit(
      page,
      serial === "emulator-5556" ? "android-fold" : "android-phone",
    );
    await dismissKeyboard();
    await page.waitForTimeout(350);
    const compact = await page.evaluate(async () => {
      const root = document.documentElement,
        saved = root.style.getPropertyValue("--viewport-height");
      try {
        root.style.setProperty("--viewport-height", "250px");
        const input = document.querySelector(".composer textarea");
        Object.getOwnPropertyDescriptor(
          HTMLTextAreaElement.prototype,
          "value",
        ).set.call(input, "COMPACT_VIEWPORT_SEND_QA");
        input.dispatchEvent(new Event("input", { bubbles: true }));
        await new Promise(requestAnimationFrame);
        await new Promise(requestAnimationFrame);
        const button = document.querySelector(
            'button[aria-label="Send message"]',
          ),
          box = button.getBoundingClientRect();
        const voice = document.querySelector(".phone-voice"),
          limit = voice?.getClientRects().length
            ? voice.getBoundingClientRect().top
            : 250;
        const upload = document.querySelector(".attachment-button"),
          uploadBox = upload.getBoundingClientRect();
        const result = {
          uploadBox: uploadBox.toJSON(),
          uploadHit: upload.contains(
            document.elementFromPoint(
              uploadBox.x + uploadBox.width / 2,
              uploadBox.y + uploadBox.height / 2,
            ),
          ),
          box: box.toJSON(),
          height: document.getElementById("root").getBoundingClientRect()
            .height,
          limit,
          hit: button.contains(
            document.elementFromPoint(
              box.x + box.width / 2,
              box.y + box.height / 2,
            ),
          ),
        };
        if (
          button.disabled ||
          result.height > 251 ||
          box.width < 44 ||
          box.height < 44 ||
          box.bottom > limit + 1 ||
          !result.hit ||
          uploadBox.width < 44 ||
          uploadBox.height < 44 ||
          !result.uploadHit
        )
          throw new Error(
            "Compact composer unreachable: " + JSON.stringify(result),
          );
        button.click();
        const deadline = performance.now() + 20000;
        while (performance.now() < deadline) {
          if (
            [...document.querySelectorAll(".block-assistant .markdown")].some(
              (e) => e.textContent.trim() === "COMPACT_VIEWPORT_SEND_QA",
            )
          )
            return result;
          await new Promise((resolve) => setTimeout(resolve, 50));
        }
        throw new Error("Compact composer did not send its message");
      } finally {
        root.style.setProperty("--viewport-height", saved);
        window.dispatchEvent(new Event("resize"));
      }
    });
    console.log(
      "PASS: compact composer stays above navigation and sends through a 44-point touch target",
      JSON.stringify(compact),
    );
  }
  mkdirSync("test-results", { recursive: true });
  writeFileSync(
    serial === "emulator-5556"
      ? "test-results/android-fold-qa.png"
      : "test-results/android-qa.png",
    (() => {
      const raw = adbRun(["exec-out", "screencap", "-p"], { encoding: null });
      const start = raw.indexOf(Buffer.from("89504e470d0a1a0a", "hex"));
      assert(start >= 0, "screencap must contain a PNG image");
      return raw.subarray(start);
    })(),
  );
  if (serial === "emulator-5554") {
    await multiHubQA({
      page,
      fixture,
      repo,
      env,
      bin,
      adbRun,
      originalGateway: metadata.hubs[0].gateway_id,
    });
    // Exercise the owner's default read + operate grant, with no admin/terminal.
    const pairOutput = execFileSync(
      join(bin, "twr-mobile-gateway"),
      ["--pair", "--pair-only", "--binary-dir", bin],
      { env, encoding: "utf8" },
    );
    const limitedCode = pairOutput.match(/Pairing code[^:]+: ([\w-]+)/)?.[1];
    assert(limitedCode);
    const duplicate = await page.evaluate(
      async ({ port, code }) => {
        try {
          await window.Capacitor.Plugins.TwrTransport.pair({
            url: `http://127.0.0.1:${port}`,
            code,
            name: "duplicate",
            hubName: "duplicate",
          });
          return "unexpected pairing";
        } catch (error) {
          return String(error);
        }
      },
      { port, code: limitedCode },
    );
    assert.match(duplicate, /already paired/);
    assert.equal(
      (
        await page.evaluate(() =>
          window.Capacitor.Plugins.TwrTransport.listHubs(),
        )
      ).hubs.length,
      2,
    );
    console.log(
      "PASS: duplicate pairing is rejected without consuming its code or storing another credential",
    );
    await page.getByRole("button", { name: /^Remote hub settings:/ }).click();
    await page
      .getByRole("button", { name: "Revoke this device", exact: true })
      .click();
    await nativeConfirm();
    await expect(page.locator(".mobile-onboarding")).toBeVisible();
    legacyHealth = true;
    for (const socket of proxySockets) socket.destroy();
    await page.getByRole("button", { name: /Pair.*hub/i }).click();
    await page
      .getByLabel("Hub name", { exact: true })
      .fill("Limited access QA");
    await page
      .getByLabel("Hub address", { exact: true })
      .fill(`http://127.0.0.1:${port}`);
    await page.getByLabel("Pairing code", { exact: true }).fill(limitedCode);
    await page.getByLabel("This device", { exact: true }).fill("Limited QA");
    await dismissKeyboard();
    await page
      .getByRole("button", { name: "Pair and connect", exact: true })
      .click();
    // Paired: the app's own header is what the next step looks in.
    await expect(page.locator(".topbar")).toBeVisible({ timeout: 30000 });
    await expect(await shellAction(page)).toBeDisabled();
    await closeHeaderActions(page);
    await phoneGo();
    await expect(
      page.getByRole("button", { name: "Machines & accounts", exact: true }),
    ).toHaveCount(0);
    console.log(
      "PASS: default device scopes disable terminals and hide admin sections",
    );
    legacyHealth = false;
    assert(
      legacyHealthReplies > 0,
      "Pairing must exercise a health response without gateway_id",
    );
    console.log(
      "PASS: native pairing remains compatible with a legacy gateway health response",
    );

    // Review loops on an operate device, then (below) on a read device.
    try {
      if (!surfacesOnly) {
        const report = await loopQA(loopDriver(), loops, {
          shots: loopShots,
          label: "android",
        });
        writeFileSync(
          join(loopShots, "android-loop-qa.json"),
          JSON.stringify(report, null, 2),
        );
        console.log("PASS: review loops on an Android phone");
        loops.releaseAll();
        // Loops on a remote box, and an ACP preset as the reviewer.
        const remote = await remoteLoopQA(loopDriver(), loops, {
          shots: loopShots,
          label: "android",
        });
        writeFileSync(
          join(loopShots, "android-remote-loop-qa.json"),
          JSON.stringify(remote, null, 2),
        );
        console.log(
          "PASS: loops on a remote box and ACP reviewers on an Android phone",
        );
      }
      // The cards, a thread's details, the conversation's header and the composer.
      await surfacesQA(loopDriver(), loops, {
        shots: loopShots,
        label: "android",
      });
      console.log("PASS: the shared surfaces' audit on an Android phone");
    } finally {
      loops.releaseAll();
      offline = false;
      adbRun(["shell", "settings", "put", "system", "font_scale", "1"]);
      adbRun(["shell", "settings", "put", "system", "user_rotation", "0"]);
      adbRun(["shell", "wm", "size", "reset"]);
    }
    const readOnlyCode = (
      await ownerCall("device.pair_begin", { scopes: ["read"] })
    ).code;
    const drawerClose = page.getByRole("button", {
      name: "Hide sidebar",
      exact: true,
    });
    if (await drawerClose.isVisible()) await drawerClose.click();
    await page.getByRole("button", { name: /^Remote hub settings:/ }).click();
    await page
      .getByRole("button", { name: "Revoke this device", exact: true })
      .click();
    await nativeConfirm();
    await expect(page.locator(".mobile-onboarding")).toBeVisible();
    await page.getByRole("button", { name: /Pair.*hub/i }).click();
    await page.getByLabel("Hub name", { exact: true }).fill("Read only QA");
    await page
      .getByLabel("Hub address", { exact: true })
      .fill(`http://127.0.0.1:${port}`);
    await page.getByLabel("Pairing code", { exact: true }).fill(readOnlyCode);
    await page.getByLabel("This device", { exact: true }).fill("Read only QA");
    await dismissKeyboard();
    await page
      .getByRole("button", { name: "Pair and connect", exact: true })
      .click();
    await expect(page.locator(".connection-status")).toContainText(
      "Hub connected",
      { timeout: 30000 },
    );
    await expect(page.locator(".composer textarea")).toBeDisabled();
    await expect(
      page.getByRole("button", { name: "Send message", exact: true }),
    ).toBeDisabled();
    await expect(page.getByLabel("Upload files", { exact: true })).toHaveCount(
      0,
    );
    await expect
      .poll(
        () =>
          page.evaluate(() => window.twr.rpc("hub.info").then((r) => r.pid)),
        { timeout: 30000 },
      )
      .toBe(hubPid);
    await dismissKeyboard();
    await page.getByRole("button", { name: /^Remote hub settings:/ }).click();
    const localAppearance = page.getByRole("dialog");
    await localAppearance
      .getByRole("button", { name: "Light", exact: true })
      .click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await localAppearance
      .getByRole("button", { name: "Dark", exact: true })
      .click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await localAppearance
      .getByRole("button", { name: "Done", exact: true })
      .click();
    console.log(
      "PASS: read-only grants disable hub mutations and retain local appearance controls",
    );
    if (!surfacesOnly)
      try {
        const report = await loopReadOnlyQA(loopDriver(), loops, {
          shots: loopShots,
          label: "android",
          step: 60,
        });
        writeFileSync(
          join(loopShots, "android-loop-qa-read.json"),
          JSON.stringify(report, null, 2),
        );
      } finally {
        loops.releaseAll();
      }
    if (!surfacesOnly)
      console.log("PASS: review loops on a read-only Android device");
    // The loops' last look leaves a thread's peek open, over a page that answers nothing.
    const peekClose = page.locator("#twr-inspector [data-drawer-close]");
    if (await peekClose.isVisible()) await peekClose.click();
    const stopped = new Promise((resolve) => fixtureHub.once("exit", resolve));
    fixtureHub.kill("SIGTERM");
    await stopped;
    const oldPid = hubPid;
    fixtureHub = spawn(join(bin, "twr"), ["hub"], {
      env,
      stdio: ["ignore", "ignore", "pipe"],
    });
    fixtureHub.stderr.on("data", (chunk) => {
      stderr += chunk;
    });
    await expect
      .poll(
        () => {
          try {
            return JSON.parse(
              execFileSync(join(bin, "twr"), ["info", "--json"], {
                env,
                encoding: "utf8",
                timeout: 5000,
              }),
            ).pid;
          } catch {
            return oldPid;
          }
        },
        { timeout: 30000 },
      )
      .toBe(fixtureHub.pid);
    hubPid = fixtureHub.pid;
    await expect
      .poll(
        () =>
          page.evaluate(async () => {
            try {
              return (await window.twr.rpc("hub.info")).pid;
            } catch (error) {
              window.__qaRestartError = String(error);
              return 0;
            }
          }),
        { timeout: 30000 },
      )
      .toBe(hubPid);
    await page.getByRole("button", { name: /^Remote hub settings:/ }).click();
    await page
      .getByRole("button", { name: "Revoke this device", exact: true })
      .click();
    await nativeConfirm();
    await expect(page.locator(".mobile-onboarding")).toBeVisible();
    console.log(
      "PASS: the persistent gateway owner reconnects safely after a hub restart and revokes the device",
    );
  }
  assert.deepEqual(errors, []);
  console.log(
    `PASS: Android ${serial === "emulator-5556" ? "foldable" : "phone"} QA`,
  );
} catch (error) {
  mkdirSync("test-results", { recursive: true });
  writeFileSync("test-results/android-gateway.log", stderr);
  if (page) {
    console.error(await page?.locator("body").innerText());
    console.error(
      "Hub restart diagnostic:",
      await page?.evaluate(() => window.__qaRestartError),
      "child",
      fixtureHub?.pid,
      fixtureHub?.exitCode,
    );
    console.error(
      "Layout diagnostic:",
      await page?.evaluate(async () => ({
        width: innerWidth,
        height: innerHeight,
        visualHeight: visualViewport?.height,
        root: document.documentElement.style.cssText,
        fold: await window.Capacitor.Plugins.TwrLayout.current(),
        dock: document
          .querySelector(".terminal-dock")
          ?.getBoundingClientRect()
          .toJSON(),
      })),
    );
    console.error("Gateway:", stderr.slice(-5000));
    const hubLog = join(fixture, "hub.log");
    if (existsSync(hubLog))
      console.error(readFileSync(hubLog, "utf8").slice(-5000));
    await page
      ?.screenshot({ path: "test-results/android-failure.png" })
      .catch(() => {});
  }
  throw error;
} finally {
  if (serial === "emulator-5556") {
    try {
      adbRun(["shell", "settings", "put", "system", "user_rotation", "0"]);
      adbRun(["shell", "cmd", "device_state", "state", "2"]);
    } catch {}
  }
  for (const socket of proxySockets) socket.destroy();
  await new Promise((resolve) => (proxy ? proxy.close(resolve) : resolve()));
  await Promise.all(devices.map((d) => d.close().catch(() => {})));
  try {
    adbRun(["shell", "am", "force-stop", "tools.twr.mobile.dev"]);
  } catch {}
  if (hubPaused)
    try {
      process.kill(hubPid, "SIGCONT");
    } catch {}
  gateway?.kill();
  fixtureHub?.kill();
  if (hubPid) {
    try {
      process.kill(hubPid, "SIGTERM");
    } catch {}
  }
  await new Promise((r) => setTimeout(r, 1500));
  stopFixture(join(bin, "twr"), env);
  rmSync(fixture, {
    recursive: true,
    force: true,
    maxRetries: 20,
    retryDelay: 100,
  });
}
