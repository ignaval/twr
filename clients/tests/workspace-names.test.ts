import { describe, expect, it } from "vitest";
import { workspaceIdSchema, workspaceSchema } from "../desktop/validation";
import {
  commands,
  firstOrchestratorCommand,
  parameters,
} from "../shared/commands";

// `twr_core::paths`: a name is shown only (any case, spaces, punctuation); an id names what
// is kept on disk.
describe("workspace names and ids", () => {
  it("takes a name with capitals, spaces and punctuation as a selector", () => {
    for (const name of ["Work", "My Project", "R&D: café #1!", "日本", "a"])
      expect(workspaceSchema.safeParse(name).success, name).toBe(true);
    for (const name of ["", " a", "a ", "-a", "a\nb", "x".repeat(65)])
      expect(workspaceSchema.safeParse(name).success, name).toBe(false);
  });
  it("keeps ids to lowercase letters, digits and -", () => {
    expect(workspaceIdSchema.safeParse("my-project-2").success).toBe(true);
    for (const id of ["My Project", "Work", "-a", "a-"])
      expect(workspaceIdSchema.safeParse(id).success, id).toBe(false);
  });
});

describe("choosing the first orchestrator", () => {
  const orch = commands.find((c) => c.id === "orch")!;
  it("asks for the first one only, without a handoff to ask for", () => {
    const first = firstOrchestratorCommand(orch);
    expect(first.id).toBe("orch");
    expect(first.title).toBe("Choose your orchestrator");
    expect(first.fields.map((f) => f.key)).not.toContain("summary");
    expect(first.fields.map((f) => f.key)).not.toContain("wait_secs");
    expect(parameters(first, { runtime: "codex", model: "o5" })).toEqual({
      runtime: "codex",
      model: "o5",
      first: true,
    });
  });
  it("leaves the switch as it was", () => {
    expect(parameters(orch, { runtime: "codex" })).not.toHaveProperty("first");
  });
});
