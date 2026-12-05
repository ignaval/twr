import { expect } from "@playwright/test";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { basename, join } from "node:path";

/** Real UI captures. Only call from packaged-smoke's disposable fake-runtime fixture. */
export async function captureUI(page, { hubPids } = {}) {
  const boot = await page.evaluate(() => window.twr.bootstrap());
  if (!basename(boot.home).startsWith("twr-package-"))
    throw new Error(
      "UI captures require the disposable packaged-app QA fixture",
    );
  if (!hubPids)
    throw new Error("UI captures require the fixture's hub cleanup registry");
  const directory = "test-results/ui";
  mkdirSync(directory, { recursive: true });
  const captures = [];
  const checks = [];
  const rpc = (method, params = {}) =>
    page.evaluate(({ method, params }) => window.twr.rpc(method, params), {
      method,
      params,
    });
  // The sidebar is a drawer, closed until the header's ≡ opens it; going somewhere closes it.
  const drawer = async () => {
    if (!(await page.locator("#twr-sidebar").isVisible()))
      await page
        .getByRole("button", { name: "Show sidebar", exact: true })
        .click();
  };
  const nav = async (name) => {
    await drawer();
    if (name === "Settings")
      return page
        .locator(".sidebar-footer")
        .getByRole("button", { name, exact: true })
        .click();
    const manage = page.locator(".manage-nav");
    if ((await manage.getAttribute("open")) === null)
      await manage.locator("summary").click();
    return manage.getByRole("button", { name, exact: true }).click();
  };
  // The orchestrator from the drawer; the thread grid with ⌘G (its own toggle); Needs you is
  // the attention dock expanded, from the command palette.
  const primary = async (name) => {
    if (String(name) === String(/^Orchestrator/)) {
      await drawer();
      return page
        .locator(".workspace-entry.current .workspace-orchestrator")
        .click();
    }
    if (String(name) === String(/^Thread grid/)) {
      if (!(await page.locator(".thread-grid").isVisible()))
        await page.keyboard.press("ControlOrMeta+g");
      return page.locator(".thread-grid").waitFor();
    }
    await page.keyboard.press("ControlOrMeta+k");
    await page
      .getByRole("textbox", { name: "Search commands", exact: true })
      .fill("Needs you");
    await page.getByRole("option", { name: /^Needs you/ }).click();
    return page.locator(".attention-dock.expanded").waitFor();
  };
  // An item of the header's ⋯ menu.
  const more = async (name) => {
    const menu = page.locator(".topbar .conversation-menu");
    if ((await menu.getAttribute("open")) === null)
      await menu.locator("summary").first().click();
    await menu
      .locator(".actions-menu-items button")
      .filter({ hasText: name })
      .first()
      .click();
  };
  const closeDialog = () =>
    page
      .getByRole("dialog")
      .getByRole("button", { name: "Close dialog", exact: true })
      .click();
  const snap = async (name) => {
    await page.mouse.move(0, 0);
    await page.evaluate(async () => {
      await document.fonts.ready;
      document.activeElement?.blur();
      await new Promise(requestAnimationFrame);
      await new Promise(requestAnimationFrame);
    });
    const path = join(directory, `mac-${name}.png`);
    await page.screenshot({ path, animations: "disabled" });
    const metrics = await page.evaluate(() => {
      const typography = {};
      for (const selector of [
        ".topbar",
        ".thread-card-title > b",
        ".thread-card-runtime",
        ".markdown",
        ".composer textarea",
        ".dialog h2",
        ".field",
      ]) {
        const element = [...document.querySelectorAll(selector)].find(
          (node) => node.getClientRects().length,
        );
        if (!element) continue;
        const style = getComputedStyle(element);
        typography[selector] = {
          font: style.fontFamily,
          size: style.fontSize,
          lineHeight: style.lineHeight,
          color: style.color,
        };
      }
      return {
        theme: document.documentElement.dataset.theme,
        viewport: { width: innerWidth, height: innerHeight },
        horizontalOverflow: document.documentElement.scrollWidth > innerWidth,
        typography,
      };
    });
    expect(metrics.horizontalOverflow, name + " must fit the window").toBe(
      false,
    );
    captures.push({ name, path, ...metrics });
  };
  const visibleDialogError = async (dialog, name) => {
    const error = dialog.locator(".error-banner").first();
    await error.waitFor();
    const measure = () =>
      error.evaluate((element) => {
        const box = element.getBoundingClientRect();
        const container = element.closest(".dialog").getBoundingClientRect();
        const center = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
        const hit = document.elementFromPoint(center.x, center.y);
        return {
          inside:
            box.width > 0 &&
            box.height > 0 &&
            box.left >= container.left &&
            box.right <= container.right + 1 &&
            box.top >= container.top &&
            box.bottom <= container.bottom + 1 &&
            box.top >= 0 &&
            box.bottom <= innerHeight,
          unobscured: !!hit && element.contains(hit),
          box: box.toJSON(),
          dialog: container.toJSON(),
        };
      });
    await expect
      .poll(
        async () => {
          const result = await measure();
          return result.inside && result.unobscured;
        },
        {
          message: name + " must remain visible inside the dialog",
          timeout: 5000,
        },
      )
      .toBe(true);
    checks.push({ name, ...(await measure()) });
  };
  const palette = async (appearance) => {
    await page
      .locator(".topbar")
      .getByRole("button", { name: "Commands", exact: true })
      .click();
    await page
      .getByRole("textbox", { name: "Search commands", exact: true })
      .fill("thread");
    await snap(`${appearance}-commands`);
    await closeDialog();
  };
  const newThread = async (appearance, captureError = false) => {
    await more("New thread");
    const create = page.getByRole("dialog", {
      name: "New thread",
      exact: true,
    });
    await create.locator("#field-project").fill("demo");
    await create.locator("#field-name").fill("result-filters");
    await snap(`${appearance}-new-thread`);
    if (captureError) {
      await create
        .locator("#field-project")
        .fill(join(boot.home, "missing-project"));
      await create.locator('button[type="submit"]').click();
      await visibleDialogError(create, `${appearance}-new-thread-error`);
      await snap(`${appearance}-new-thread-error`);
    }
    await closeDialog();
  };
  const theme = async (value) => {
    await nav("Settings");
    await page.getByRole("tab", { name: "General", exact: true }).click();
    await page
      .getByRole("heading", { name: "Appearance", exact: true })
      .waitFor();
    await page.getByRole("button", { name: value, exact: true }).click();
    await expect(page.locator("html")).toHaveAttribute(
      "data-theme",
      value.toLowerCase(),
    );
  };
  const conversation = async () => {
    await primary(/^Orchestrator/);
    await page
      .locator(".block-assistant")
      .filter({ hasText: "Search is ready for review" })
      .waitFor();
    const details = page.getByRole("button", {
      name: "Close thread details",
      exact: true,
    });
    if (await details.isVisible()) await details.click();
    await page
      .getByRole("textbox", { name: "Message orchestrator", exact: true })
      .fill("Run the integration tests, then prepare a summary.");
    await page.evaluate(() => {
      const scroller = document.querySelector(".conversation-scroll");
      scroller.scrollTop = 0;
    });
  };

  // A separate real workspace keeps earlier QA history and benchmark dumps out of the shots.
  await drawer();
  await page
    .getByRole("button", { name: "New workspace", exact: true })
    .click();
  const workspace = page.getByRole("dialog", {
    name: "Workspaces",
    exact: true,
  });
  await workspace
    .getByLabel("New workspace name", { exact: true })
    .fill("product");
  await workspace
    .getByRole("button", { name: "Create workspace", exact: true })
    .click();
  await expect
    .poll(
      () => page.evaluate(async () => (await window.twr.bootstrap()).workspace),
      { timeout: 30000 },
    )
    .toBe("product");
  await page
    .locator(".connection-status")
    .filter({ hasText: "Hub connected" })
    .waitFor({ state: "attached" });
  hubPids.add((await rpc("hub.info")).pid);
  for (const name of ["search-api", "web-ui", "release-notes"])
    await rpc("thread.new", {
      project: "demo",
      name,
      runtime: "fake",
      mode: "manual",
    });
  const summaries = [
    [
      "search-api",
      "Cursor pagination is ready, with stable ordering and empty-state coverage.",
    ],
    ["release-notes", "Changelog and migration notes are ready for review."],
  ];
  for (const [thread, summary] of summaries) {
    // The fake adapter echoes injected setup context. A real summary section lets
    // the hub's normal report extraction choose the useful outcome instead.
    await rpc("thread.send", { thread, prompt: `## Summary\n\n${summary}` });
    await expect
      .poll(
        async () => (await rpc("thread.get", { thread })).last_report?.summary,
        { timeout: 30000 },
      )
      .toBe(summary);
  }
  // The fake adapter raises a real revision-bound permission without running this command.
  await rpc("thread.send", {
    thread: "web-ui",
    prompt: "!perm Bash npm run test:integration",
  });
  await expect
    .poll(
      async () =>
        (await rpc("attention.list", { all: true })).some(
          (item) => item.reason === "permission",
        ),
      { timeout: 30000 },
    )
    .toBe(true);
  await rpc("say", {
    to: "orchestrator",
    message:
      "## Search is ready for review\n\nCursor pagination and the changelog are complete. Web UI needs permission to run integration tests.\n\n```ts\nawait search({ query, after: cursor, limit: 25 });\n```\n\nAfter testing, I can prepare the review.",
  });

  await theme("Dark");
  await conversation();
  for (const [thread, summary] of summaries)
    await expect(
      page
        .locator(".thread-list .thread-card")
        .filter({ hasText: thread })
        .locator(".thread-card-summary"),
    ).toHaveText(summary);
  await snap("dark-conversation");
  // A crew chip opens the worker's drawer beside the orchestrator, on its transcript; ✕
  // gives focus back to the chip.
  const chip = page
    .locator(".crew .crew-chip")
    .filter({ hasText: "search-api" });
  await chip.click();
  await page.locator("#twr-inspector .worker-tail").waitFor();
  await snap("dark-worker-drawer");
  await page
    .getByRole("button", { name: "Close thread details", exact: true })
    .click();
  await expect(chip).toBeFocused();
  // Responsive viewport checks run inside the real native client and Chromium engine.
  for (const width of [1000, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    await conversation();
    await snap(`dark-conversation-${width}`);
  }
  await page.setViewportSize({ width: 1360, height: 900 });
  await primary(/^Thread grid/);
  await page
    .locator(".thread-grid .thread-card")
    .filter({ hasText: "search-api" })
    .waitFor();
  await snap("dark-grid");
  await page
    .locator(".thread-grid .thread-card")
    .filter({ hasText: "search-api" })
    .click();
  await page
    .getByRole("button", { name: "Show thread details", exact: true })
    .click();
  await snap("dark-inspector");
  await page
    .getByRole("button", { name: "Close thread details", exact: true })
    .click();
  await primary(/^Needs you/);
  await page
    .locator(".attention-dock.expanded .attention-card")
    .filter({ hasText: "npm run test:integration" })
    .waitFor();
  await snap("dark-permission");
  await conversation();
  await palette("dark");
  await newThread("dark", true);
  await nav("Settings");
  await page.getByRole("tab", { name: "General", exact: true }).click();
  await page
    .getByRole("heading", { name: "Appearance", exact: true })
    .waitFor();
  await snap("dark-settings");
  await theme("Light");
  await conversation();
  await snap("light-conversation");
  await primary(/^Thread grid/);
  await page
    .locator(".thread-grid .thread-card")
    .filter({ hasText: "search-api" })
    .click();
  await page
    .getByRole("button", { name: "Show thread details", exact: true })
    .click();
  await snap("light-inspector");
  await page
    .getByRole("button", { name: "Close thread details", exact: true })
    .click();
  await primary(/^Needs you/);
  await page
    .locator(".attention-dock.expanded .attention-card")
    .filter({ hasText: "npm run test:integration" })
    .waitFor();
  await snap("light-permission");
  await conversation();
  await palette("light");
  await newThread("light", true);
  await theme("Dark");
  await conversation();

  // Trigger a genuine safe validation error; an empty shell command never executes.
  await page.setViewportSize({ width: 1000, height: 900 });
  const composer = page.getByRole("textbox", {
    name: "Message orchestrator",
    exact: true,
  });
  await composer.fill("!");
  await page.getByRole("button", { name: "Send message", exact: true }).click();
  const toast = page.locator('.toast[role="alert"]');
  await toast.waitFor();
  await expect(toast).toContainText("Enter a shell command");
  const toastGeometry = await toast.evaluate((element) => {
    const box = element.getBoundingClientRect();
    const composer = document
      .querySelector(".composer")
      .getBoundingClientRect();
    const send = document
      .querySelector('[aria-label="Send message"]')
      .getBoundingClientRect();
    const intersects = (a, b) =>
      a.left < b.right &&
      a.right > b.left &&
      a.top < b.bottom &&
      a.bottom > b.top;
    const hit = document.elementFromPoint(
      box.x + box.width / 2,
      box.y + box.height / 2,
    );
    return {
      inside:
        box.left >= 0 &&
        box.top >= 0 &&
        box.right <= innerWidth &&
        box.bottom <= innerHeight,
      unobscured: !!hit && element.contains(hit),
      overlapsComposer: intersects(box, composer),
      overlapsSend: intersects(box, send),
      box: box.toJSON(),
      composer: composer.toJSON(),
      send: send.toJSON(),
    };
  });
  expect(toastGeometry.inside).toBe(true);
  expect(toastGeometry.unobscured).toBe(true);
  expect(toastGeometry.overlapsComposer).toBe(false);
  expect(toastGeometry.overlapsSend).toBe(false);
  checks.push({ name: "dark-toast-1000", ...toastGeometry });
  await snap("dark-toast-1000");
  await page
    .getByRole("button", { name: "Dismiss error", exact: true })
    .click();
  await page.setViewportSize({ width: 1360, height: 900 });
  await conversation();

  // Long text stays in real transcript events; disclosure controls change the actual UI.
  const input = JSON.stringify({
    file: "src/search.test.ts",
    checks: Array.from(
      { length: 32 },
      (_, n) =>
        `Case ${n + 1}: pagination preserves stable ordering, empty results, and keyboard focus after navigation.`,
    ),
  });
  const longPrompt =
    "## Release verification checklist\n\n" +
    Array.from(
      { length: 24 },
      (_, n) =>
        `- Check ${n + 1}: Verify pagination, accessible result counts, and a stable empty state.`,
    ).join("\n") +
    "\n!tool Read " +
    input +
    "\nReview checklist ready.";
  await rpc("thread.send", { thread: "release-notes", prompt: longPrompt });
  await primary(/^Thread grid/);
  await page
    .locator(".thread-grid .thread-card")
    .filter({ hasText: "release-notes" })
    .click();
  await page
    .locator(".block-assistant")
    .getByText("Review checklist ready.", { exact: true })
    .waitFor();
  const user = page
    .locator(".block-user")
    .filter({ hasText: "Release verification checklist" });
  await expect(user.locator(".message-expand")).toHaveAttribute(
    "aria-expanded",
    "false",
  );
  await user.evaluate((element) => element.scrollIntoView({ block: "start" }));
  const collapsedUserHeight = await user
    .locator(".message-body")
    .evaluate((element) => element.getBoundingClientRect().height);
  await expect(user.locator(".message-body")).not.toContainText("Check 24:");
  await snap("dark-long-message-collapsed");
  await user.locator(".message-expand").click();
  await expect(user.locator(".message-expand")).toHaveAttribute(
    "aria-expanded",
    "true",
  );
  const expandedUserHeight = await user
    .locator(".message-body")
    .evaluate((element) => element.getBoundingClientRect().height);
  expect(expandedUserHeight).toBeGreaterThan(collapsedUserHeight + 20);
  await user.evaluate((element) => element.scrollIntoView({ block: "start" }));
  await expect(user.locator(".message-body")).toContainText("Check 24:");
  await expect(user.locator(".message-body")).toContainText("Case 32:");
  await snap("dark-long-message-expanded");
  await user.locator(".message-meta").hover();
  await user.getByRole("button", { name: "Copy message", exact: true }).click();
  expect(execFileSync("/usr/bin/pbpaste", { encoding: "utf8" })).toBe(
    longPrompt,
  );
  await user.locator(".message-expand").click();
  const conversationMenu = page.locator(".topbar .conversation-menu");
  const showTools = conversationMenu.locator(".actions-menu-items > button", {
    hasText: "Show tool calls",
  });
  if ((await showTools.getAttribute("aria-pressed")) !== "true")
    await more("Show tool calls");
  const tool = page
    .locator(".block-tool")
    .filter({ hasText: "src/search.test.ts" });
  await tool.waitFor();
  await tool.evaluate((element) => element.scrollIntoView({ block: "start" }));
  await snap("dark-long-tool-collapsed");
  await tool.locator("details > summary").first().click();
  const toolExpand = tool.locator(".message-expand");
  await expect(toolExpand).toHaveAttribute("aria-expanded", "false");
  const collapsedToolHeight = await tool
    .locator(".message-body")
    .evaluate((element) => element.getBoundingClientRect().height);
  await tool.evaluate((element) => element.scrollIntoView({ block: "start" }));
  await expect(tool.locator(".message-body")).not.toContainText("Case 32:");
  await snap("dark-long-tool-open-clamped");
  await toolExpand.click();
  await expect(toolExpand).toHaveAttribute("aria-expanded", "true");
  const expandedToolHeight = await tool
    .locator(".message-body")
    .evaluate((element) => element.getBoundingClientRect().height);
  expect(expandedToolHeight).toBeGreaterThan(collapsedToolHeight + 20);
  await tool.evaluate((element) => element.scrollIntoView({ block: "start" }));
  expect(await tool.locator(".message-body").textContent()).toBe(
    input + "\n\nok",
  );
  await snap("dark-long-tool-expanded");
  await tool.locator(".message-meta").hover();
  await tool.getByRole("button", { name: "Copy message", exact: true }).click();
  expect(execFileSync("/usr/bin/pbpaste", { encoding: "utf8" })).toBe(
    input + "\n\nok",
  );
  checks.push({
    name: "long-content-disclosures",
    collapsedUserHeight,
    expandedUserHeight,
    collapsedToolHeight,
    expandedToolHeight,
  });
  await conversation();

  // Native popup menus are outside page.screenshot. Record read-only source/OS evidence.
  let systemAppearance = "light";
  try {
    if (
      execFileSync("/usr/bin/defaults", ["read", "-g", "AppleInterfaceStyle"], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
      }).trim() === "Dark"
    )
      systemAppearance = "dark";
  } catch {}
  // A select styled as the app's are: the sidebar no longer shows one.
  const nativeControls = await page.evaluate(() => {
    const element = document.body.appendChild(document.createElement("select"));
    const root = getComputedStyle(document.documentElement),
      style = getComputedStyle(element);
    queueMicrotask(() => element.remove());
    return {
      appAppearance: document.documentElement.dataset.theme,
      webColorScheme: root.colorScheme,
      selectColorScheme: style.colorScheme,
      selectColor: style.color,
      selectBackground: style.backgroundColor,
    };
  });
  const nativeThemeSource = [
    "desktop/main.ts",
    "desktop/preload.ts",
    "shared/appearance.ts",
  ].map((path) => {
    const lines = readFileSync(path, "utf8").split("\n");
    return {
      path,
      lines: lines
        .flatMap((text, index) =>
          /nativeTheme|themeSource|setAppearance|twr:appearance|twr:app-appearance/.test(
            text,
          )
            ? [{ line: index + 1, text: text.trim() }]
            : [],
        )
        .slice(0, 30),
    };
  });
  checks.push({
    name: "native-controls-appearance",
    systemAppearance,
    ...nativeControls,
    sourceEvidence: nativeThemeSource,
    note: "OS popup surfaces are not included by web-content screenshots; system appearance was read without modification.",
  });
  writeFileSync(
    join(directory, "mac-metrics.json"),
    JSON.stringify(
      {
        date: new Date().toISOString(),
        fixture:
          "Real packaged Mac application, disposable Rust hub, deterministic fake runtime",
        captures,
        checks,
      },
      null,
      2,
    ) + "\n",
  );
  console.log(`PASS: ${captures.length} real-app UI captures in ${directory}`);
}
