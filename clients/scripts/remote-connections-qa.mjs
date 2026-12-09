// Renderer contract smoke. Native security is exercised in desktop-remote.test.ts.
import { chromium, expect } from "@playwright/test";
import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { resolve, extname } from "node:path";
import assert from "node:assert/strict";
const dist = resolve("dist");
const server = createServer((request, response) => {
  try {
    const file = resolve(
      dist,
      `.${new URL(request.url, "http://localhost").pathname}`,
    );
    if (!file.startsWith(`${dist}/`)) throw new Error("Invalid asset");
    response.setHeader(
      "Content-Type",
      { ".html": "text/html", ".js": "text/javascript", ".css": "text/css" }[
        extname(file)
      ] || "application/octet-stream",
    );
    response.end(readFileSync(file));
  } catch {
    response.statusCode = 404;
    response.end();
  }
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
let browser;
try {
  browser = await chromium.launch({
    executablePath: process.env.TWR_CHROMIUM_PATH,
  });
  const page = await browser.newPage({
    viewport: { width: 1360, height: 900 },
  });
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.addInitScript(() => {
    const boot = {
      workspace: "default",
      hostId: "local",
      platform: "darwin",
      home: "/tmp",
      version: "0.3.0",
      theme: null,
      terminals: [],
    };
    const hub = {
      id: "11111111-1111-4111-8111-111111111111",
      name: "Saved workstation",
      url: "https://remote.example:47321",
      scopes: ["read"],
      gateway_id: "gateway-test",
    };
    const listeners = new Set();
    const vault = new Map();
    const rpc = async (method) =>
      method === "hub.info"
        ? { workspace: "default", hostname: "local", version: "0.3.0" }
        : method === "runtime.status"
          ? []
          : method === "desktop.subscribe"
            ? {
                threads: [],
                attention: [],
                decisions: [],
                decisions_seen: 0,
                head: 0,
              }
            : {};
    window.twrLocal = {
      bootstrap: async () => boot,
      connect: async () => ({ workspace: "default" }),
      rpc,
      cli: async () => ({
        stdout: '[{"name":"default"}]',
        stderr: "",
        code: 0,
      }),
      catalog: async () => [],
      onEvent: () => () => {},
      configRead: async () => ({
        content: "",
        hash: "a".repeat(64),
        path: "/tmp/config",
        settings: {},
      }),
      terminalFocus: () => {},
      terminalAck: () => {},
      terminalWrite: () => {},
      terminalResize: () => {},
      pickDirectory: async () => null,
      quit: async () => {},
      copyText: async () => {},
      openExternal: async () => {},
      reveal: async () => {},
      exportText: async () => {},
      setAppearance: async () => {},
      secureRead: async (key) => vault.get(key) || null,
      secureWrite: async (key, value) => vault.set(key, value),
      secureDelete: async (key) => vault.delete(key),
      // This computer's voice (desktop/preload.ts): kept on a remote hub, but for its speaker.
      voiceStatus: async () => ({ available: true, local: true }),
      voiceSetup: async () => ({ available: true, local: true }),
      voiceArm: async () => {},
      voiceTranscribe: async () => ({ text: "" }),
      voiceSpeaker: async () => ({
        running: false,
        active: false,
        name: "fixture desktop",
        playing: false,
        paused: false,
        queued: 0,
      }),
      voiceSay: async () => "completed",
      voiceSayStop: async () => {},
      screenReader: async () => false,
    };
    window.twrRemote = {
      settings: async () => null,
      gatewayStatus: async () => ({
        running: true,
        runningVersion: "0.2.0",
        listen: "0.0.0.0:47321",
        restartRequired: !window.fixtureRestarted,
      }),
      cancelInvitation: async () => {
        window.fixtureCancelled = true;
      },
      listHubs: async () => ({ hubs: [hub] }),
      deactivateLocal: async () => {},
      restart: async () => {
        window.fixtureRestarted = true;
        return {
          url: "https://host.example:47321",
          gatewayId: "local-gateway",
          tls: true,
        };
      },
      setup: async () => ({
        url: "https://host.example:47321",
        gatewayId: "local-gateway",
        tls: false,
        restartRequired: true,
        runningVersion: "0.2.0",
        advisory: "This fixture gateway needs an explicit restart.",
      }),
      invite: async ({ scopes }) => {
        window.fixtureInvitationScope = scopes;
        return {
          url: "https://host.example:47321",
          code: "ABCD234567",
          expiresAt: Date.now() + 300000,
        };
      },
      pair: async () => hub,
      removeHub: async () => {},
      connect: async () => {
        for (const listener of listeners)
          listener({ message: { type: "authenticated", framing: true } });
      },
      disconnect: async () => {},
      updateRoutes: async () => {},
      addListener: async (event, listener) => {
        // Network events never fire in this fixture.
        if (event !== "message") return { remove: async () => {} };
        listeners.add(listener);
        return { remove: async () => listeners.delete(listener) };
      },
      send: async ({ message }) => {
        const call = JSON.parse(message);
        let result = {};
        if (call.method === "bootstrap")
          result = {
            ...boot,
            hostId: hub.id,
            scopes: hub.scopes,
            allowed_methods: ["hub.info", "thread.list", "attention.list"],
            read_methods: ["hub.info", "thread.list", "attention.list"],
          };
        if (call.method === "cli")
          result = { stdout: '[{"name":"default"}]', stderr: "", code: 0 };
        if (call.method === "rpc") {
          // What is asked of the hub's speakers, as asked (desktop/remote-hub-api.ts).
          if (call.params.method.startsWith("speech."))
            window.fixtureSpeech.push({
              method: call.params.method,
              params: call.params.params || {},
            });
          result = await rpc(call.params.method);
        }
        // The gateway's speaker for this app (desktop/remote-speaker.ts): attached at once.
        if (call.method === "voice-speaker") {
          window.fixtureSpeakerOps.push(call.params);
          const op = call.params.op;
          if (op === "start")
            window.fixtureSpeaker = {
              ...window.fixtureSpeaker,
              running: true,
              workspace: "default",
              device: "dev-qa",
              attachment: "a-qa",
            };
          if (op === "stop")
            window.fixtureSpeaker = {
              ...window.fixtureSpeaker,
              running: false,
              attachment: undefined,
            };
          result = window.fixtureSpeaker;
          if (op === "start" || op === "stop")
            setTimeout(() => {
              for (const listener of listeners)
                listener({
                  message: {
                    type: "voice-device-speaker",
                    speaker: window.fixtureSpeaker,
                  },
                });
            }, 0);
        }
        for (const listener of listeners)
          listener({ message: { id: call.id, result } });
      },
    };
    window.fixtureListeners = listeners;
    window.fixtureSpeech = [];
    window.fixtureSpeakerOps = [];
    window.fixtureSpeaker = {
      running: false,
      playing: false,
      paused: false,
      queued: 0,
      live: false,
      name: "qa desktop",
    };
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/index.html`);
  await page.getByRole("button", { name: /^Computer: .+ — switch$/ }).click();
  await page.getByRole("tab", { name: "Let other devices connect" }).click();
  // Certificate mode is under Advanced; the default needs no certificate.
  await page.getByText("Advanced", { exact: true }).click();
  await page.getByLabel("Use my own certificate").check();
  await page
    .getByLabel("Public HTTPS address")
    .fill("https://host.example:47321");
  // The fixture has no file dialog, so the paths are typed (Edit path).
  for (const [kind, path] of [
    ["certificate", "/tmp/fullchain.pem"],
    ["private key", "/tmp/private.pem"],
  ]) {
    const edit = page.getByRole("button", { name: `Edit path to the ${kind}` });
    if (await edit.count()) await edit.click();
  }
  await page.getByLabel("TLS certificate path").fill("/tmp/fullchain.pem");
  await page.getByLabel("TLS private key path").fill("/tmp/private.pem");
  await page.getByLabel("Device access").selectOption("read");
  await page
    .getByRole("button", { name: "Start gateway and check connection" })
    .click();
  const restart = page.getByRole("button", {
    name: "Restart gateway with these settings",
  });
  await restart.waitFor();
  assert.equal(
    await page
      .getByRole("button", { name: "Create one-use invitation" })
      .count(),
    0,
  );
  await restart.click();
  assert.equal(await page.evaluate(() => window.fixtureRestarted), undefined);
  await page
    .getByRole("button", {
      name: "Confirm restart · close gateway terminal sessions",
    })
    .click();
  assert.equal(await page.evaluate(() => window.fixtureRestarted), true);
  await page.getByLabel("Device access").selectOption("terminal");
  assert.equal(
    await page
      .getByRole("button", { name: "Create one-use invitation" })
      .isVisible(),
    true,
    "Scope changes must preserve the successful TLS check",
  );
  await page.getByLabel("Device access").selectOption("read");
  await page.getByRole("button", { name: "Create one-use invitation" }).click();
  await page
    .getByRole("img", {
      name: "Scan this one-use twr pairing invitation with your phone",
    })
    .waitFor();
  await page.getByText("ABCD234567", { exact: true }).waitFor();
  assert.equal(
    await page.evaluate(() => window.fixtureInvitationScope),
    "read",
  );
  await expect
    .poll(() =>
      page
        .getByRole("img", {
          name: "Scan this one-use twr pairing invitation with your phone",
        })
        .evaluate((image) => {
          const box = image.getBoundingClientRect();
          const dialog = image.closest(".dialog").getBoundingClientRect();
          return (
            box.top >= dialog.top &&
            box.bottom <= dialog.bottom &&
            box.left >= dialog.left &&
            box.right <= dialog.right
          );
        }),
    )
    .toBe(true);
  if (process.env.TWR_CONNECTIONS_SCREENSHOT)
    await page.screenshot({ path: process.env.TWR_CONNECTIONS_SCREENSHOT });
  await page.getByRole("tab", { name: "Connect to another computer" }).click();
  await page
    .getByRole("article")
    .filter({ hasText: "Saved workstation" })
    .getByRole("button", { name: "Connect", exact: true })
    .click();
  await page
    .getByRole("button", { name: /^Computer: .+ — switch$/ })
    .filter({ hasText: "Saved workstation" })
    .waitFor();
  assert.equal(await page.evaluate(() => window.fixtureListeners.size), 1);
  // The voice dock on the remote hub, in the message box: this computer's microphone and
  // recognizer (push to talk beside Send, Hands-free among its tools), and a speaker the
  // hub's gateway runs for this app.
  const composer = page.locator("form.composer");
  const voiceDock = composer.getByRole("button", {
    name: "Dictate a message",
    exact: true,
  });
  await voiceDock.waitFor();
  assert.equal(
    await composer
      .locator(".composer-voice-tools")
      .getByRole("button", { name: "Hands-free voice" })
      .count(),
    1,
  );
  assert.deepEqual(
    await page.evaluate(() => ({
      transcribe: typeof window.twr.voiceTranscribe,
      say: typeof window.twr.voiceSay,
      speaker: typeof window.twr.voiceSpeaker,
    })),
    { transcribe: "function", say: "function", speaker: "function" },
  );
  // A message's play button names no speaker: it reaches this app's speaker of the hub's
  // gateway (started with live reading as it was), never every speaker of the hub.
  await page.evaluate(() =>
    window.twr.rpc("speech.request", { thread: "T", seq: 1 }),
  );
  assert.deepEqual(
    await page.evaluate(() =>
      window.fixtureSpeech.filter((c) => c.method === "speech.request"),
    ),
    [
      {
        method: "speech.request",
        params: { thread: "T", seq: 1, attachment: "a-qa" },
      },
    ],
  );
  assert.ok(
    await page.evaluate(() =>
      window.fixtureSpeakerOps.some(
        (op) =>
          op.op === "start" && op.keep_live === true && op.kind === "desktop",
      ),
    ),
  );
  await page.evaluate(() => {
    window.fixtureOldRemote = window.twr;
  });
  await page.getByRole("button", { name: /^Computer: .+ — switch$/ }).click();
  await page
    .getByRole("button", { name: "This computer", exact: true })
    .click();
  await page
    .getByRole("button", { name: /^Computer: .+ — switch$/ })
    .filter({ hasText: "This computer" })
    .waitFor();
  assert.equal(await page.evaluate(() => window.fixtureListeners.size), 0);
  // Leaving the hub stopped this app's speaker there: nothing more of it is read here.
  assert.equal(
    await page.evaluate(() => window.fixtureSpeakerOps.at(-1)?.op),
    "stop",
  );
  // Back on this computer's hub: the dock, and its own speaker, as before.
  await voiceDock.waitFor();
  assert.equal(
    await page.evaluate(() => typeof window.twr.voiceSpeaker),
    "function",
  );
  assert.match(
    await page.evaluate(async () => {
      try {
        await window.fixtureOldRemote.rpc("hub.info");
        return "accepted";
      } catch (error) {
        return error.message;
      }
    }),
    /closed/,
  );
  assert.deepEqual(errors, []);
  console.log(
    "Connection UI passed: expiring QR, read-only hub selection, voice dock and read-aloud on the remote hub and back, local return, listener cleanup, stale API fencing.",
  );
} finally {
  await browser?.close();
  await new Promise((resolve) => server.close(resolve));
}
