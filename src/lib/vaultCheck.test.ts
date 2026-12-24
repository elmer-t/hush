import { describe, expect, it } from "vitest";
import type { VaultCheck } from "$lib/api";
import { withDamageHint } from "$lib/damageHint";
import { checkParts, checkStepText, checkSummary, partStateText, rebuildStepText } from "$lib/vaultCheck";

const check = (extra: Partial<VaultCheck> = {}): VaultCheck => ({
  verdict: "healthy",
  stopped: false,
  skipped: [],
  notesRead: 812_345,
  notesTotal: 812_345,
  pages: [],
  notes: [],
  structure: [],
  searchIndex: [],
  millis: 1000,
  ...extra,
});

describe("checkStepText", () => {
  it("names the step and counts notes", () => {
    expect(checkStepText(null)).toBe("Starting");
    expect(checkStepText({ step: "pages", done: 0, total: 0 })).toMatch(/^Step 1 of 4/);
    expect(checkStepText({ step: "notes", done: 0, total: 0 })).toBe("Step 2 of 4: reading notes");
    expect(checkStepText({ step: "notes", done: 12_000, total: 812_345 })).toBe(
      "Step 2 of 4: reading notes, 12,000 of 812,345",
    );
    expect(checkStepText({ step: "searchIndex", done: 0, total: 0 })).toMatch(/^Step 4 of 4/);
  });
});

describe("rebuildStepText", () => {
  it("counts the notes indexed", () => {
    expect(rebuildStepText(null)).toBe("Checking the free disk space");
    expect(rebuildStepText({ step: "searchIndex", done: 4_000, total: 812_345 })).toBe(
      "Indexing notes, 4,000 of 812,345",
    );
  });
});

describe("checkSummary", () => {
  it("says a healthy vault is healthy", () => {
    expect(checkSummary(check())).toBe("No damage found. 812,345 of 812,345 notes were read.");
  });

  it("points at the rebuild when only the search index is damaged", () => {
    const text = checkSummary(check({ verdict: "searchIndex", searchIndex: ["x"] }));
    expect(text).toMatch(/^The search index is damaged\. Nothing else is damaged\./);
    expect(text).toMatch(/Rebuild the search index to repair it\.$/);
  });

  it("doesn't call a stopped check healthy, or its index damage the only damage", () => {
    expect(checkSummary(check({ stopped: true, skipped: ["structure", "searchIndex"] }))).toMatch(/^Stopped before the end/);
    const text = checkSummary(check({ verdict: "searchIndex", searchIndex: ["x"], stopped: true, skipped: ["searchIndex"] }));
    expect(text).not.toMatch(/Nothing else/);
  });

  it("warns against editing a vault that is damaged elsewhere", () => {
    const text = checkSummary(check({ verdict: "damaged", pages: ["HMAC verification failed for page 12"], notesRead: 10 }));
    expect(text).toMatch(/Don't edit notes/);
    expect(text).not.toMatch(/Rebuild/);
    expect(text).toMatch(/10 of 812,345 notes were read\.$/);
  });
});

describe("checkParts", () => {
  it("lists the four parts with their state", () => {
    const parts = checkParts(check({ searchIndex: ["a", "b"], stopped: true, skipped: ["structure", "searchIndex"] }));
    expect(parts.map((p) => [p.label, partStateText(p)])).toEqual([
      ["Pages of the vault file", "OK"],
      ["Notes", "OK"],
      ["Tables and indexes", "Not checked"],
      ["Search index", "2 problems"],
    ]);
    expect(partStateText(checkParts(check({ notes: ["x"] }))[1])).toBe("1 problem");
  });
});

describe("withDamageHint", () => {
  it("points a damage report at Check and repair, and leaves other errors alone", () => {
    const fts = 'Fts5: corruption found reading blob 824633720833 from table "notes_fts".';
    expect(withDamageHint("database", fts)).toBe(
      `${fts} The vault reports damage: check it under Settings → Storage → Check and repair.`,
    );
    expect(withDamageHint("database", "Database disk image is malformed.")).toMatch(/Check and repair\.$/);
    expect(withDamageHint("database", "Database is locked.")).toBe("Database is locked.");
    expect(withDamageHint("invalidTitle", "Invalid title: malformed.")).toBe("Invalid title: malformed.");
  });
});
