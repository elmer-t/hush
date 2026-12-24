// Text for Settings → Storage → Check and repair (see `db::repair` in the backend).
import type { CheckProgress, CheckStep, VaultCheck, VaultUpgrade } from "$lib/api";

const count = (n: number) => n.toLocaleString("en-US");

/** What a running check is doing now. */
export function checkStepText(progress: CheckProgress | null): string {
  switch (progress?.step) {
    case "pages":
      return "Step 1 of 4: checking every page of the vault file";
    case "notes":
      return progress.total > 0
        ? `Step 2 of 4: reading notes, ${count(progress.done)} of ${count(progress.total)}`
        : "Step 2 of 4: reading notes";
    case "structure":
      return "Step 3 of 4: checking tables and indexes";
    case "searchIndex":
      return "Step 4 of 4: comparing the search index with the notes";
    default:
      return "Starting";
  }
}

/** How far a running rebuild is. */
export function rebuildStepText(progress: VaultUpgrade | null): string {
  if (!progress) return "Checking the free disk space";
  return `Indexing notes, ${count(progress.done)} of ${count(progress.total)}`;
}

/** The conclusion of a check, in one or two sentences. */
export function checkSummary(check: VaultCheck): string {
  const read = `${count(check.notesRead)} of ${count(check.notesTotal)} notes were read.`;
  if (check.verdict === "damaged") {
    return (
      "The vault file is damaged in more than the search index. Don't edit notes in this vault. " +
      "Keep a copy of the vault file as it is now, and restore a backup if you have one. " +
      read
    );
  }
  if (check.verdict === "searchIndex") {
    const rest = check.stopped ? " The check was stopped, so not every part ran." : " Nothing else is damaged.";
    return `The search index is damaged.${rest} ${read} Rebuild the search index to repair it.`;
  }
  if (check.stopped) return `Stopped before the end. No damage was found in the parts that ran. ${read}`;
  return `No damage found. ${read}`;
}

export type CheckPart = { step: CheckStep; label: string; state: "ok" | "problems" | "skipped"; problems: string[] };

const LABELS: Record<CheckStep, string> = {
  pages: "Pages of the vault file",
  notes: "Notes",
  structure: "Tables and indexes",
  searchIndex: "Search index",
};

/** The four parts of a check, each with what it found. */
export function checkParts(check: VaultCheck): CheckPart[] {
  const found: Record<CheckStep, string[]> = {
    pages: check.pages,
    notes: check.notes,
    structure: check.structure,
    searchIndex: check.searchIndex,
  };
  return (Object.keys(LABELS) as CheckStep[]).map((step) => {
    const problems = found[step];
    // The structure step also checks the search index, so a problem found there
    // counts even when the index's own step was skipped.
    const state = problems.length > 0 ? "problems" : check.skipped.includes(step) ? "skipped" : "ok";
    return { step, label: LABELS[step], state, problems };
  });
}

/** `OK`, `Not checked`, `2 problems`. */
export function partStateText(part: CheckPart): string {
  if (part.state === "ok") return "OK";
  if (part.state === "skipped") return "Not checked";
  return part.problems.length === 1 ? "1 problem" : `${part.problems.length} problems`;
}
