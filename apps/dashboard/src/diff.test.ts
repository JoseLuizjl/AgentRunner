import { describe, expect, it } from "vitest";

import { patchLines, patchesByFile } from "./diff";

const patch = [
  "diff --git a/docs/read me.md b/docs/read me.md",
  "new file mode 100644",
  "index 0000000..bfa6551",
  "--- /dev/null",
  "+++ b/docs/read me.md",
  "@@ -0,0 +1 @@",
  "+notes",
  "diff --git a/logo.png b/logo.png",
  "Binary files a/logo.png and b/logo.png differ",
  "diff --git a/lib.rs b/lib.rs",
  "--- a/lib.rs",
  "+++ b/lib.rs",
  "@@ -1,2 +1,2 @@",
  " fn one() {}",
  "--- removed comment",
  "+++ added comment",
  "",
].join("\n");

describe("session diffs", () => {
  it("splits a patch per file, including paths with spaces and binary files", () => {
    const sections = patchesByFile(patch);
    expect([...sections.keys()]).toEqual(["docs/read me.md", "logo.png", "lib.rs"]);
    expect(sections.get("logo.png")).toContain("Binary files");
    expect(sections.get("docs/read me.md")).not.toContain("lib.rs");
  });

  it("classifies lines by position, so content that looks like a header stays content", () => {
    const kinds = patchLines(patchesByFile(patch).get("lib.rs") ?? "").map((line) => line.kind);
    expect(kinds).toEqual(["meta", "meta", "meta", "hunk", "context", "del", "add"]);
  });

  it("keeps the part of a truncated patch that arrived", () => {
    const cut = patch.slice(0, patch.indexOf("fn one"));
    const sections = patchesByFile(cut);
    expect(sections.get("lib.rs")).toContain("@@ -1,2 +1,2 @@");
  });
});
