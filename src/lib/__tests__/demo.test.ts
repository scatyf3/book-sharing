import guide from "../../../docs/guide.md?raw";
import { describe, expect, it } from "vitest";
import { DEMO_NOTES, DEMO_PEOPLE, demoBundle } from "../demo";

// The guide's paragraphs, as the EPUB builder splits them.
const paragraphs = guide
  .split(/\r?\n/)
  .map((l) => l.trim())
  .filter((l) => l && !l.startsWith("# "));

describe("demo notes", () => {
  it("quote text that appears exactly once in the guide, inside one paragraph", () => {
    for (const n of DEMO_NOTES) {
      const hits = paragraphs.filter((p) => p.includes(n.quote));
      expect(hits, n.quote).toHaveLength(1);
      expect(hits[0].split(n.quote)).toHaveLength(2);
      if (n.color === "none") expect(hits[0], "paragraph comments quote the whole paragraph").toBe(n.quote);
    }
  });

  it("builds a bundle authored only by demo people, with unique ids", () => {
    const b = demoBundle({ id: "book", title: "t", author: "a" }, 1_000_000_000_000);
    const ids = new Set(DEMO_PEOPLE.map((p) => p.id));
    for (const row of [...b.annotations, ...b.replies, ...b.likes]) expect(ids.has(row.authorId)).toBe(true);
    const keys = [...b.annotations.map((a) => a.id), ...b.replies.map((r) => r.id)];
    expect(new Set(keys).size).toBe(keys.length);
    expect(b.annotations.every((a) => a.anchorBook !== "book")).toBe(true);
    for (const r of b.replies) expect(b.annotations.some((a) => a.id === r.annotationId)).toBe(true);
  });
});
