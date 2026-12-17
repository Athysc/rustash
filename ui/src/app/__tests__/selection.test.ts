import { describe, expect, it } from "vitest";
import type { TreeEntry } from "../../services/types";
import { clampDepth, draftSummary, nothingSelected, setChecked, sourceSummary, triState, type Children, type Sel } from "../selection";

const dir = (name: string): TreeEntry => ({ name, isDir: true, hidden: false, size: 0, expandable: true, depthLimited: false });
const file = (name: string): TreeEntry => ({ name, isDir: false, hidden: false, size: 1, expandable: false, depthLimited: false });

/** Documents/{Archive/{2019/, 2020/, old.txt}, Work/{a.txt, b.txt}, notes.txt} */
const TREE: Record<string, TreeEntry[]> = {
  "": [dir("Archive"), dir("Work"), file("notes.txt")],
  Archive: [dir("2019"), dir("2020"), file("old.txt")],
  Work: [file("a.txt"), file("b.txt")],
};
const kids: Children = (d) => TREE[d];
const sel = (): Sel => ({ unchecked: [], uncheckedFiles: [] });

describe("tri-state tree selection", () => {
  it("starts as the whole folder", () => {
    const s = sel();
    expect(triState(s, "")).toBe("checked");
    expect(triState(s, "Archive/2019")).toBe("checked");
    expect(draftSummary(s, kids)).toBe("Whole folder");
  });

  it("unchecking a child makes its parents mixed", () => {
    const s = sel();
    setChecked(s, kids, "Archive/2019", true, false);
    expect(s.unchecked).toEqual(["Archive/2019"]);
    expect(triState(s, "Archive/2019")).toBe("unchecked");
    expect(triState(s, "Archive")).toBe("mixed");
    expect(triState(s, "")).toBe("mixed");
    expect(triState(s, "Archive/2020")).toBe("checked");
    expect(triState(s, "Archive/20")).toBe("checked"); // a name prefix is not a parent
    expect(draftSummary(s, kids)).toBe("3 of 3 items (some partly)");
  });

  it("unchecking a folder covers everything in it and drops redundant entries", () => {
    const s = sel();
    setChecked(s, kids, "Archive/2019", true, false);
    setChecked(s, kids, "Archive/old.txt", false, false);
    setChecked(s, kids, "Archive", true, false);
    expect(s).toEqual({ unchecked: ["Archive"], uncheckedFiles: [] });
    expect(triState(s, "Archive/2020/deep/x")).toBe("unchecked");
    expect(draftSummary(s, kids)).toBe("2 of 3 items");
  });

  it("checking a mixed or unchecked folder selects all of it", () => {
    const s = sel();
    setChecked(s, kids, "Work/a.txt", false, false);
    expect(triState(s, "Work")).toBe("mixed");
    setChecked(s, kids, "Work", true, true);
    expect(s).toEqual(sel());
  });

  it("checking an item inside an unchecked folder brings back only that branch", () => {
    const s = sel();
    setChecked(s, kids, "Archive", true, false);
    expect(setChecked(s, kids, "Archive/2020", true, true)).toBe(true);
    expect(s.unchecked.sort()).toEqual(["Archive/2019"]);
    expect(s.uncheckedFiles).toEqual(["Archive/old.txt"]);
    expect(triState(s, "Archive")).toBe("mixed");
    expect(triState(s, "Archive/2020")).toBe("checked");
    // Without the folder's children loaded nothing changes.
    const t = sel();
    setChecked(t, kids, "Archive", true, false);
    expect(setChecked(t, () => undefined, "Archive/2020", true, true)).toBe(false);
    expect(t.unchecked).toEqual(["Archive"]);
  });

  it("a folder whose children are all unchecked becomes one unchecked folder", () => {
    const s = sel();
    setChecked(s, kids, "Work/a.txt", false, false);
    setChecked(s, kids, "Work/b.txt", false, false);
    expect(s).toEqual({ unchecked: ["Work"], uncheckedFiles: [] });
  });

  it("knows when nothing is selected, and select all / clear", () => {
    const s = sel();
    expect(nothingSelected(s, kids)).toBe(false);
    setChecked(s, kids, "", true, false);
    expect(nothingSelected(s, kids)).toBe(true);
    expect(triState(s, "")).toBe("mixed");
    expect(draftSummary(s, kids)).toBe("0 of 3 items");
    setChecked(s, kids, "", true, true);
    expect(s).toEqual(sel());
  });

  it("clamps the tree depth to 1–8 with 2 as the default", () => {
    expect(clampDepth(0)).toBe(1);
    expect(clampDepth(-4)).toBe(1);
    expect(clampDepth(2)).toBe(2);
    expect(clampDepth("5")).toBe(5);
    expect(clampDepth(8.4)).toBe(8);
    expect(clampDepth(99)).toBe(8);
    expect(clampDepth(undefined)).toBe(2);
    expect(clampDepth("deep")).toBe(2);
  });

  it("summarises sources for the dashboard", () => {
    const none = { unchecked: 0, topTotal: null, topSelected: null, nested: false };
    expect(sourceSummary({ kind: "folder", selection: none })).toBe("whole folder");
    expect(sourceSummary({ kind: "file", selection: none })).toBe("single file");
    expect(sourceSummary({ kind: "folder", selection: { unchecked: 4, topTotal: 7, topSelected: 3, nested: false } })).toBe("3 of 7 items");
    expect(sourceSummary({ kind: "folder", selection: { unchecked: 4, topTotal: 7, topSelected: 6, nested: true } })).toBe("6 of 7 items (some partly)");
    expect(sourceSummary({ kind: "folder", selection: { unchecked: 1, topTotal: null, topSelected: null, nested: false } })).toBe("1 item left out");
  });
});
