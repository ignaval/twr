// npm run test:decision-feed. The real shared UI over a disposable host (tests/fixtures/
// decision-feed.tsx): a phone's approvals with the keyboard open, the decision feed, open
// requests and landing. No hub or credentials. TWR_QA_SHOTS=<dir> also saves screenshots;
// TWR_QA_ONLY=shots takes them alone.
import { chromium, expect } from "@playwright/test";
import { createServer } from "vite";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const shots = process.env.TWR_QA_SHOTS;
if (shots) mkdirSync(shots, { recursive: true });
const checks = process.env.TWR_QA_ONLY !== "shots";
const server = await createServer({
  root,
  server: { host: "127.0.0.1", port: 0 },
  plugins: [
    {
      name: "decision-feed-fixture",
      configureServer(server) {
        server.middlewares.use(
          "/__decision_feed__",
          async (_request, response, next) => {
            try {
              response.setHeader("Content-Type", "text/html");
              response.end(
                await server.transformIndexHtml(
                  "/__decision_feed__",
                  `<html><head><meta name="viewport" content="width=device-width,initial-scale=1"></head>
            <body><div id="root"></div>
            <script type="module" src="/tests/fixtures/decision-feed.tsx"></script></body></html>`,
                ),
              );
            } catch (error) {
              next(error);
            }
          },
        );
      },
    },
  ],
});
let browser;
try {
  await server.listen();
  const url = `http://127.0.0.1:${server.httpServer.address().port}/__decision_feed__`;
  browser = await chromium.launch({
    executablePath: process.env.TWR_CHROMIUM_PATH,
  });
  /** Runs the jobs, a few pages at a time, then fails with everything that failed. */
  const inParallel = async (jobs, lanes = 4) => {
    const queue = [...jobs];
    const failed = [];
    await Promise.all(
      Array.from({ length: lanes }, async () => {
        for (let job; (job = queue.shift());)
          await job().catch((error) => failed.push(error));
      }),
    );
    if (failed.length)
      throw new Error(
        `${failed.length} failed:\n${failed.map((e) => e.message).join("\n\n")}`,
      );
  };
  const frames = (page) =>
    page.evaluate(
      () =>
        new Promise((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(resolve)),
        ),
    );
  const snap = async (page, name) => {
    if (!shots) return;
    await page.waitForTimeout(250);
    await page.screenshot({
      path: join(shots, `${name}.png`),
      animations: "disabled",
    });
  };
  /**
   * A page of the given size. `phone` lays it out as the mobile app does; `keyboard` as with
   * its keyboard open (the size is then what the keyboard leaves); `text` is the system's text scale.
   */
  const open = async (
    { width, height, phone = false, keyboard = false, text = 1, dark = true },
    query = "",
  ) => {
    const page = await browser.newPage({
      viewport: { width, height },
      reducedMotion: "reduce",
      colorScheme: dark ? "dark" : "light",
      deviceScaleFactor: shots ? 2 : 1,
      hasTouch: phone,
    });
    page.setDefaultTimeout(8000);
    page.errors = [];
    page.on("pageerror", (error) => page.errors.push(error.message));
    await page.addInitScript(
      ({ phone, keyboard, text, height, dark }) => {
        localStorage.setItem("twr.text-scale", String(text));
        localStorage.setItem("twr.theme", dark ? "dark" : "light");
        document.addEventListener("DOMContentLoaded", () => {
          const root = document.documentElement;
          root.dataset.theme = dark ? "dark" : "light";
          if (!phone) return;
          root.dataset.mobile = "true";
          root.dataset.keyboard = String(keyboard);
          root.style.setProperty("--viewport-height", `${height}px`);
          // mobile/src/geometry.ts's contentFit.
          const scale = Math.max(1, text);
          root.classList.toggle("short-content", height <= 400 * scale);
          root.classList.toggle("tiny-content", height <= 300 * scale);
        });
      },
      { phone, keyboard, text, height, dark },
    );
    await page.goto(`${url}?${query}`);
    await page
      .locator(".conversation-scroll .transcript-block")
      .first()
      .waitFor();
    return page;
  };
  /** The message box on a phone, with a file attached to it. */
  const attach = async (page) => {
    await page.evaluate(() =>
      document.querySelector(".app")?.removeAttribute("data-composer"),
    );
    const type = page.getByRole("button", { name: /^Type/ }).first();
    if (await type.isVisible().catch(() => false)) await type.click();
    await page
      .locator('input[type="file"][aria-label="Upload files"]')
      .setInputFiles({
        name: "qa-attachment.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("twenty-two bytes here."),
      });
    await page
      .locator(".attachment-chip, .attachment-tile")
      .first()
      .waitFor({ state: "attached" });
  };
  /** Every answer of the request on screen, whole, in view and its own at its centre. */
  const answers = (page) =>
    page
      .locator(".attention-dock .attention-options button")
      .evaluateAll((buttons) =>
        buttons.map((button) => {
          const box = button.getBoundingClientRect();
          const inside = (x, y) => {
            const hit = document.elementFromPoint(x, y);
            return !!hit && button.contains(hit);
          };
          const x = box.left + box.width / 2;
          return {
            text: button.textContent.trim(),
            width: Math.round(box.width),
            height: Math.round(box.height * 10) / 10,
            bottom: Math.round(box.bottom),
            whole:
              box.top >= 0 &&
              box.bottom <= innerHeight &&
              inside(x, box.top + 3) &&
              inside(x, box.top + box.height / 2) &&
              inside(x, box.bottom - 3),
          };
        }),
      );

  const phones = [
    ["phone", { width: 412, height: 732, phone: true }],
    [
      "phone-keyboard",
      { width: 412, height: 527, phone: true, keyboard: true },
    ],
    [
      "phone-keyboard-small",
      { width: 360, height: 380, phone: true, keyboard: true },
    ],
    [
      "phone-keyboard-largest-text",
      { width: 412, height: 527, phone: true, keyboard: true, text: 2 },
    ],
    ["phone-landscape", { width: 892, height: 390, phone: true }],
    [
      "phone-landscape-keyboard",
      { width: 892, height: 200, phone: true, keyboard: true },
    ],
    [
      "phone-landscape-keyboard-largest-text",
      { width: 892, height: 220, phone: true, keyboard: true, text: 2 },
    ],
  ];
  const approvals = phones.flatMap(([name, size]) =>
    [["permission"], ["land"], ["short", "permission", "question"]].map(
      (cards) => async () => {
        const page = await open(size);
        if (size.keyboard) await attach(page);
        await page.evaluate(
          (cards) => window.feedQA.attention(...cards),
          cards,
        );
        await page.locator(".attention-dock .attention-card").waitFor();
        if (cards.length > 1)
          await page.getByRole("button", { name: "Next request" }).click();
        await frames(page);
        await frames(page);
        await snap(
          page,
          `${name}-${cards.length > 1 ? "several" : cards[0] === "land" ? "land" : "approval"}`,
        );
        if (checks) {
          const where = `${name}, ${cards.length} request(s)`;
          const seen = await answers(page);
          expect(seen.length, where).toBeGreaterThanOrEqual(2);
          for (const answer of seen) {
            expect(answer.whole, `${where}: ${JSON.stringify(answer)}`).toBe(
              true,
            );
            expect(
              answer.height,
              `${where}: ${JSON.stringify(answer)}`,
            ).toBeGreaterThanOrEqual(44);
          }
          // The dock's own controls are whole too, not clipped by the header they sit on.
          for (const control of await page
            .locator(".attention-dock-bar button:not(:disabled)")
            .all())
            expect(
              await control.evaluate((button) => {
                const box = button.getBoundingClientRect();
                return [0.2, 0.5, 0.8].every((at) => {
                  const hit = document.elementFromPoint(
                    box.left + box.width / 2,
                    box.top + box.height * at,
                  );
                  return !!hit && button.contains(hit);
                });
              }),
              `${where}: ${await control.getAttribute("aria-label")}`,
            ).toBe(true);
          // Send stays in view under it (where the message box shows).
          const send = page.getByRole("button", { name: "Send message" });
          if (await send.isVisible())
            expect(
              await send.evaluate((n) => n.getBoundingClientRect().bottom),
              where,
            ).toBeLessThanOrEqual(size.height);
          // The arming rule: nothing answers before the buttons have been on screen 600 ms.
          const armed = page.locator('.attention-options[data-armed="true"]');
          await armed.waitFor();
          expect(page.errors, where).toEqual([]);
        }
        await page.close();
      },
    ),
  );
  await inParallel(approvals);
  if (checks)
    console.log(
      "PASS phone approvals: every answer whole, 44 px tall and armed without scrolling, with the keyboard, an attachment, the largest text, sideways, a long command and several requests",
    );
  /** Runs named checks, each on a page of its own that must raise no error. */
  const check = (name, size, query, run) => async () => {
    const page = await open(size, query);
    try {
      await run(page);
      expect(page.errors).toEqual([]);
    } catch (error) {
      error.message = `${name}: ${error.message}`;
      if (shots) await snap(page, `failed-${name.replace(/\W+/g, "-")}`);
      throw error;
    }
    await page.close();
    console.log(`PASS ${name}`);
  };
  const calls = (page, method) =>
    page.evaluate(
      (method) => window.feedQA.calls().filter((c) => c.method === method),
      method,
    );
  const desktop = { width: 1280, height: 860 };
  const fold = (page, words) =>
    page.locator(".activity-fold").filter({ hasText: words });
  const openThread = (page, name) =>
    page.locator(`.crew-chip[data-thread="${name}"]`).click();
  const behaviours = [
    check("activity folds and keeps its state", desktop, "", async (page) => {
      const first = fold(page, /updates/).first();
      await expect(first.locator("summary")).toContainText("api, web");
      await expect(first.locator(".activity-lines")).toHaveCount(0);
      await first.locator("summary").focus();
      await page.keyboard.press("Enter");
      await expect(first.locator(".activity-lines > li")).toHaveCount(6);
      await page.keyboard.press("Enter");
      await expect(first.locator(".activity-lines")).toHaveCount(0);
      // The last fold grows while it is open, and stays open once something follows it.
      await page.evaluate(() => {
        window.feedQA.activity("web started: tidy the cart", "web");
        window.feedQA.activity("api started: more tests", "api");
      });
      const last = page.locator(".activity-fold").last();
      await expect(last.locator("summary")).toContainText("2 updates");
      await last.locator("summary").click();
      await expect(last.locator("li")).toHaveCount(2);
      await page.evaluate(() =>
        window.feedQA.activity("docs started: the cart page", "docs"),
      );
      await expect(last.locator("li")).toHaveCount(3);
      await page.evaluate(() => window.feedQA.say("Both are on their way."));
      await expect(page.getByText("Both are on their way.")).toBeVisible();
      await expect(last.locator("li")).toHaveCount(3);
      // Scrolled out of the virtual list and back.
      await page.evaluate(() => {
        for (let i = 0; i < 40; i++)
          window.feedQA.say(`Reply ${i}\n\n${"A line of it.\n\n".repeat(8)}`);
      });
      // They come in taller than the list laid them out for, which is no scroll of yours:
      // the conversation goes on following its end.
      await expect
        .poll(() =>
          page
            .locator(".conversation-scroll")
            .evaluate(
              (n) =>
                n.textContent.includes("Reply 39") &&
                n.scrollHeight - n.scrollTop - n.clientHeight <= 1,
            ),
        )
        .toBe(true);
      await expect(page.locator(".jump-latest")).toHaveCount(0);
      await expect(fold(page, "3 updates")).toHaveCount(0);
      const list = page.locator(".conversation-scroll");
      await expect(async () => {
        await list.evaluate((node) => node.scrollTo({ top: 0 }));
        await frames(page);
        await expect(fold(page, "3 updates").locator("li")).toHaveCount(3, {
          timeout: 300,
        });
      }).toPass();
    }),
    check("reading above stays put", desktop, "", async (page) => {
      await page.waitForTimeout(600);
      await page.evaluate(() => {
        for (let i = 0; i < 25; i++)
          window.feedQA.say(`Reply ${i}\n\n${"A line of it.\n\n".repeat(8)}`);
      });
      const list = page.locator(".conversation-scroll");
      await expect(list).toContainText("Reply 24");
      await list.hover();
      await page.mouse.wheel(0, -1500);
      await page.waitForTimeout(400);
      const place = () =>
        list.evaluate((node) => {
          const line = node.getBoundingClientRect().top + 200;
          const row = [...node.querySelectorAll(".transcript-block")].find(
            (r) => r.getBoundingClientRect().bottom > line,
          );
          return [
            row.textContent.slice(0, 40),
            Math.round(row.getBoundingClientRect().top),
          ];
        });
      const before = await place();
      for (let i = 0; i < 8; i++) {
        await page.evaluate(
          (i) => window.feedQA.activity(`web started: step ${i}`, "web"),
          i,
        );
        await page.waitForTimeout(50);
      }
      await frames(page);
      expect(await place()).toEqual(before);
    }),
    check(
      "the next request starts at its own top",
      { width: 360, height: 380, phone: true, keyboard: true },
      "",
      async (page) => {
        await page.evaluate(() =>
          window.feedQA.attention("permission", "land"),
        );
        const area = page.locator(".attention-dock-item");
        const card = page.locator(".attention-dock .attention-card");
        await expect(card).toContainText("rm -rf");
        await area.evaluate((node) => node.scrollTo({ top: 1e6 }));
        await frames(page);
        const left = await area.evaluate((node) => node.scrollTop);
        await page.getByRole("button", { name: "Next request" }).click();
        await expect(card).toContainText("Land api");
        await frames(page);
        await frames(page);
        const [top, most, header] = await area.evaluate((node) => [
          node.scrollTop,
          node.scrollHeight - node.clientHeight,
          node.dataset.pin === "answers"
            ? node.querySelector(".attention-card > header").offsetHeight
            : 0,
        ]);
        // (Both are scrolled far enough for the check to say something.)
        expect(Math.min(left, most)).toBeGreaterThan(header + 20);
        expect(Math.abs(top - header)).toBeLessThanOrEqual(1);
      },
    ),
    check(
      "an update about an open request keeps its size",
      desktop,
      "",
      async (page) => {
        await page.evaluate(() => {
          window.feedQA.attention("short");
          window.feedQA.activity("api asks: Run cargo test", "api", {
            attn_id: "perm2",
          });
        });
        const words = page
          .locator(".conversation-scroll .transcript-block:not(.block-quiet)")
          .filter({ hasText: "Run cargo test" });
        await expect(words).toHaveCount(1);
        await page.evaluate(() => window.feedQA.attention());
        await expect(words).toHaveCount(0);
        await expect(page.locator(".activity-fold").last()).toContainText(
          "api asks: Run cargo test",
        );
      },
    ),
    check("a thread's own conversation", desktop, "", async (page) => {
      await openThread(page, "api");
      await page.getByRole("button", { name: /Open full/ }).click();
      const step = page.locator(".quiet-fold").filter({
        hasText: "Review loop · scope",
      });
      await expect(step).toHaveCount(1);
      await expect(page.locator(".conversation-scroll")).not.toContainText(
        "You are the reviewer's scout",
      );
      await expect(page.getByText("No messages from you yet")).toHaveCount(0);
      await step.locator("summary").click();
      await expect(step).toContainText("You are the reviewer's scout");
      await snap(page, "desktop-thread-loop-step");
    }),
    check("requests open and drop", desktop, "", async (page) => {
      const strip = page.getByRole("region", { name: "Open requests" });
      const chip = strip.getByRole("button", {
        name: /Add retries to checkout/,
      });
      await expect(chip).toHaveAttribute("aria-expanded", "false");
      await chip.click();
      await snap(page, "desktop-request-open");
      // A thread's status is the live one.
      await page.evaluate(() =>
        window.feedQA.setThread("web", { status: "waiting" }),
      );
      const web = strip.locator(".request-thread").filter({ hasText: "web" });
      await expect(web).toContainText("waiting");
      await web.click();
      await expect(page.locator("#twr-inspector")).toContainText("web");
      await page.keyboard.press("Escape");
      await strip.locator(".request-menu > summary").click();
      await strip.getByRole("button", { name: "Drop request…" }).click();
      expect(await calls(page, "request.drop")).toEqual([]);
      await snap(page, "desktop-request-drop");
      await page
        .getByRole("dialog")
        .getByRole("button", { name: "Drop request" })
        .click();
      await expect(strip).toHaveCount(0);
      expect((await calls(page, "request.drop")).map((c) => c.params)).toEqual([
        { id: "r1" },
      ]);
      // Another one opens: the hub's event brings it.
      await page.evaluate(() => {
        window.feedQA.setRequests([
          { id: "r2", title: "Fix the login page", state: "open", threads: [] },
        ]);
        window.feedQA.control("request.opened", { id: "r2" });
      });
      await expect(strip).toContainText("Fix the login page");
    }),
    check("landing asks once and arms", desktop, "", async (page) => {
      await openThread(page, "web");
      const drawer = page.locator("#twr-inspector");
      await expect(drawer).toContainText("web");
      await expect(drawer.getByText(/^Land on/)).toHaveCount(0);
      await openThread(page, "api");
      const land = drawer.getByRole("button", { name: "Land on main…" });
      await snap(page, "desktop-land-action");
      await land.first().click();
      expect((await calls(page, "thread.land")).map((c) => c.params)).toEqual([
        { threads: ["api"] },
      ]);
      const card = page
        .locator(".attention-card")
        .filter({ hasText: "Land api on main?" });
      await expect(card).toHaveCount(1);
      const button = card.getByRole("button", { name: /Land$/ });
      await button.click({ force: true });
      expect(await calls(page, "attention.respond")).toEqual([]);
      await expect(card.locator(".land-commits > li")).toHaveCount(5);
      await expect(card).toContainText("and 18 more");
      await expect(card).toContainText(
        "The retry budget is not covered by a test",
      );
      await snap(page, "desktop-land-card");
      await page.locator('.attention-options[data-armed="true"]').waitFor();
      await button.click();
      await expect
        .poll(async () =>
          (await calls(page, "attention.respond")).map((c) => c.params),
        )
        .toEqual([{ attn_id: "land1", revision: 1, answer: "Land" }]);
      // Checked again as it lands: main moved meanwhile.
      await page.evaluate(() => {
        window.feedQA.attention();
        window.feedQA.control("attention.resolved", {
          attn_id: "land1",
          ext: {
            twr: {
              landed: {
                landed: [],
                refused: [
                  { thread: "api", name: "api", why: "main moved since." },
                ],
              },
            },
          },
        });
      });
      await expect(
        page.getByRole("dialog", { name: "api did not land" }),
      ).toContainText("main moved since.");
    }),
    check("a refusal goes to the thread", desktop, "refuse", async (page) => {
      await openThread(page, "api");
      await page
        .locator("#twr-inspector")
        .getByRole("button", { name: "Land on main…" })
        .first()
        .click();
      const dialog = page.getByRole("dialog", { name: "api did not land" });
      await expect(dialog).toContainText("conflicts in src/client.rs");
      await snap(page, "desktop-land-refused");
      await dialog.getByRole("button", { name: "Send to thread" }).click();
      await expect(page.locator(".composer textarea")).toHaveValue(
        /conflicts in src\/client\.rs/,
      );
      await expect(page.locator(".composer textarea")).toBeFocused();
      expect(await calls(page, "thread.send")).toEqual([]);
    }),
    check("a landed thread says so", desktop, "", async (page) => {
      await openThread(page, "docs");
      const drawer = page.locator("#twr-inspector");
      await expect(drawer).toContainText("landed on main");
      await expect(drawer.getByText(/Review loop/)).toHaveCount(0);
    }),
    check(
      "the consent notice is one line, and nothing is sent before a choice",
      { width: 420, height: 760 },
      "consent",
      async (page) => {
        const notice = page.locator(".assistance-notice");
        await expect(notice).toBeVisible();
        const { height } = await notice.boundingBox();
        expect(height).toBeLessThanOrEqual(48);
        const details = notice.locator("p");
        await expect(details).toBeHidden();
        await snap(page, "narrow-consent");
        await notice.getByRole("button", { name: "Details" }).click();
        await expect(details).toContainText("Anthropic");
        await expect(details).toContainText("OpenAI");
        await expect(details).toContainText("never attention requests");
        await snap(page, "narrow-consent-details");
        const sent = async () => [
          ...(await calls(page, "suggest.next")),
          ...(await calls(page, "summary.thread")),
        ];
        expect(await sent()).toEqual([]);
        await notice
          .getByRole("button", { name: "Continue with configured features" })
          .click();
        await expect(notice).toHaveCount(0);
      },
    ),
    check("a hub without any of it", desktop, "old-hub", async (page) => {
      await openThread(page, "api");
      await expect(page.locator("#twr-inspector")).toContainText("api");
      await expect(page.getByText(/^Land on/)).toHaveCount(0);
      await expect(page.locator(".request-strip")).toHaveCount(0);
      // Its routine updates fold, as before; the others stay as they were.
      await expect(page.locator(".activity-fold")).toHaveCount(1);
      await expect(page.locator(".conversation-scroll")).toContainText(
        "review loop started",
      );
    }),
  ];
  if (checks) await inParallel(behaviours);
  const windows = [
    ["desktop", { width: 1280, height: 860 }],
    ["desktop-light", { width: 1280, height: 860, dark: false }],
    ["narrow", { width: 420, height: 760 }],
    ["phone-feed", { width: 412, height: 780, phone: true }],
  ];
  await inParallel(
    windows.map(([name, size]) => async () => {
      const page = await open(size);
      const top = () =>
        page
          .locator(".conversation-scroll")
          .evaluate((node) => node.scrollTo({ top: 0 }));
      await top();
      await frames(page);
      await snap(page, `${name}-feed`);
      await page.locator(".activity-fold > summary").first().click();
      await page.locator(".outcome-more").first().click();
      await frames(page);
      await top();
      await snap(page, `${name}-feed-open`);
      await page.evaluate(() => window.feedQA.attention("land"));
      await page.locator(".attention-dock .attention-card").waitFor();
      await frames(page);
      await snap(page, `${name}-land`);
      await page.close();
    }),
  );
} finally {
  await browser?.close();
  await server.close();
}
