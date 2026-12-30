import { describe, expect, it } from "vitest";
import { dockPin } from "../shared/dockLayout";

/* What stays put in the attention dock as a request scrolls (shared/dockLayout.ts). The sizes
 * are a phone's: 46 px of header and controls, 58 of answers (44 and their padding). The real
 * layout is checked in a browser by scripts/decision-feed-qa.mjs. */
const phone = { header: 46, answers: 58, bar: 46, line: 20 };

describe("what the attention dock pins", () => {
  it("keeps the header and the answers while a line of the request fits between them", () => {
    expect(dockPin({ ...phone, area: 215 })).toBe("all");
    expect(dockPin({ ...phone, area: 46 + 58 + 20 })).toBe("all");
  });
  it("lets the header go before the answers", () => {
    // Sideways, with the keyboard up.
    expect(dockPin({ ...phone, area: 46 + 58 + 19 })).toBe("answers");
    // The largest text: a taller header, answers and line in the same room.
    expect(
      dockPin({ header: 60, answers: 66, bar: 46, line: 40, area: 130 }),
    ).toBe("answers");
  });
  it("never lays the answers under the dock's own controls", () => {
    expect(dockPin({ ...phone, area: 46 + 58 })).toBe("answers");
    expect(dockPin({ ...phone, area: 46 + 57 })).toBe("none");
    // A loop's setup: its controls are a row above the area.
    expect(dockPin({ ...phone, bar: 0, area: 58 })).toBe("answers");
  });
  it("lets answers taller than the area scroll: pinned, the first could never show", () => {
    expect(dockPin({ ...phone, answers: 240, area: 215 })).toBe("none");
  });
});
