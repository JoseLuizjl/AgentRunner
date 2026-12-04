export interface DiffFile {
  path: string;
  /** `null` for binary files. */
  additions: number | null;
  deletions: number | null;
}

export interface SessionDiff {
  unavailable: string | null;
  files: DiffFile[];
  patch: string;
  truncated: boolean;
}

export type PatchLineKind = "meta" | "hunk" | "add" | "del" | "context";

export interface PatchLine {
  kind: PatchLineKind;
  text: string;
}

const HEADER = /^diff --git a\/(.*) b\/\1$/;

/** Splits a unified diff (generated without rename detection) into one section per file path. */
export function patchesByFile(patch: string): Map<string, string> {
  const sections = new Map<string, string>();
  let path: string | null = null;
  let lines: string[] = [];
  const flush = () => {
    if (path !== null) sections.set(path, lines.join("\n"));
  };
  for (const line of patch.split("\n")) {
    if (line.startsWith("diff --git ")) {
      flush();
      path = HEADER.exec(line)?.[1] ?? null;
      lines = [];
    }
    lines.push(line);
  }
  flush();
  return sections;
}

/** Classifies each line of one file's patch; header lines only count as such before the first hunk. */
export function patchLines(section: string): PatchLine[] {
  let inHunk = false;
  return section
    .replace(/\n$/, "")
    .split("\n")
    .map((text) => {
      if (text.startsWith("@@")) {
        inHunk = true;
        return { kind: "hunk", text };
      }
      if (!inHunk || text.startsWith("diff --git ")) {
        inHunk = false;
        return { kind: "meta", text };
      }
      if (text.startsWith("+")) return { kind: "add", text };
      if (text.startsWith("-")) return { kind: "del", text };
      return { kind: "context", text };
    });
}
