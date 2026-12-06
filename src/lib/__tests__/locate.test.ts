import { describe, expect, it } from "vitest";
import { TextIndex, findQuote, sanitizeAnchor } from "../locate";

describe("TextIndex", () => {
  it("drops whitespace and maps characters back to their chunk", () => {
    const idx = new TextIndex(["读书 的", "\n意义 ", "ab"]);
    expect(idx.text).toBe("读书的意义ab");
    expect([idx.chunk[3], idx.offset[3]]).toEqual([1, 1]); // 意
    expect([idx.chunk[2], idx.offset[2]]).toEqual([0, 3]); // 的
  });
});

describe("findQuote", () => {
  const para = "读书的意义在于相遇。";
  const text = new TextIndex([`第一章${para}第二章${para}第三章`]).text;

  it("picks the occurrence whose context matches", () => {
    const m = findQuote(text, { quote: "读书的意义", prefix: "第二章", suffix: "在于" })!;
    expect(text.slice(0, m.start).endsWith("第二章")).toBe(true);
    expect(text.slice(m.start, m.end)).toBe("读书的意义");
  });

  it("ignores whitespace differences between files", () => {
    const m = findQuote(text, { quote: "读书 的\n意义", prefix: "第 三", suffix: "" });
    expect(m).not.toBeNull();
  });

  it("returns null when the passage is not in this file", () => {
    expect(findQuote(text, { quote: "不存在的句子", prefix: "", suffix: "" })).toBeNull();
    expect(findQuote(text, { quote: "  ", prefix: "", suffix: "" })).toBeNull();
  });
});

describe("sanitizeAnchor", () => {
  it("keeps well-formed anchors", () => {
    expect(sanitizeAnchor({ kind: "epub", cfi: "epubcfi(/6/2!/4/2,/1:0,/1:3)" }).kind).toBe("epub");
    expect(sanitizeAnchor({ kind: "pdf", rects: [{ page: 2, x: 0.1, y: 0.2, w: 0.3, h: 0.02 }] })).toEqual({
      kind: "pdf",
      rects: [{ page: 2, x: 0.1, y: 0.2, w: 0.3, h: 0.02 }],
    });
  });

  it("rejects anything that could inject into styles or break rendering", () => {
    expect(sanitizeAnchor({ kind: "pdf", rects: [{ page: 1, x: "0;background:url(x)", y: 0, w: 0, h: 0 }] })).toEqual({ kind: "none" });
    expect(sanitizeAnchor({ kind: "epub", cfi: "javascript:alert(1)" })).toEqual({ kind: "none" });
    expect(sanitizeAnchor(null)).toEqual({ kind: "none" });
    expect(sanitizeAnchor({ kind: "pdf", rects: [] })).toEqual({ kind: "none" });
  });
});
