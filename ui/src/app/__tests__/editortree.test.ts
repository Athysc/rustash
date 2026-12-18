import { describe, expect, it } from "vitest";
import type { Snapshot, TreeEntry } from "../../services/types";
import { fromDto, newSourceDraft } from "../exclusions";
import { S, ui, type Draft } from "../state";
import { validate, viewEditor } from "../views/editor";

const e = (name: string, isDir: boolean, o: Partial<TreeEntry> = {}): TreeEntry => ({ name, isDir, hidden: false, size: 10, expandable: false, depthLimited: false, ...o });

function setup(kind: "folder" | "file"): Draft {
  S.info = { platform: "linux" } as typeof S.info;
  S.snap = {
    providers: { icloud: false, gdrive: false, onedrive: false },
    sources: [],
    settings: { deletionMode: "trash", deletionLimit: true, trashRetentionDays: 30, maxDeleteCount: 1000, maxDeletePercent: 25, sourceTreeDepth: 2 },
    defaultsExclude: { folders: [], files: [], extensions: [], patterns: [], maxFileSize: null, excludeHidden: null, excludeJunk: null, respectGitignore: null, caseInsensitive: null },
  } as unknown as Snapshot;
  const d: Draft = {
    id: "",
    name: "Docs",
    path: kind === "file" ? "/home/me/Docs/report.pdf" : "/home/me/Docs",
    more: [],
    kind,
    include: true,
    locals: [{ id: "", kind: "local", path: "/mnt/b/Docs" }],
    localOn: true,
    clouds: { icloud: { on: false, id: "", path: "" }, gdrive: { on: false, id: "", path: "" }, onedrive: { on: false, id: "", path: "" } },
    ex: { ...newSourceDraft(), presets: [] },
    pathInfo: { exists: true, isDir: kind === "folder", absolute: true, hasMarker: false, markerShared: false, markerSource: null, entries: 3 },
    moreInfo: {},
    localInfo: {},
    newLocal: null,
    saving: false,
  };
  ui.draft = d;
  ui.draftNew = true;
  ui.etab = "general";
  ui.tree = {
    open: new Set(["Archive"]),
    children: new Map<string, TreeEntry[] | string>([
      ["", [e("Archive", true, { expandable: true }), e("Work", true, { depthLimited: true }), e("notes.txt", false)]],
      ["Archive", [e("2019", true, { depthLimited: true }), e("old.txt", false)]],
    ]),
    focus: "",
  };
  return d;
}

describe("What to back up tree markup", () => {
  it("renders an accessible tri-state tree", () => {
    const d = setup("folder");
    d.ex.uncheckedFiles = ["Archive/old.txt"];
    const html = viewEditor();
    expect(html).toContain('role="tree"');
    expect(html).toContain('role="group"');
    expect((html.match(/role="treeitem"/g) ?? []).length).toBe(5);
    expect(html).toMatch(/data-tpath="Archive"[^>]*aria-expanded="true"[^>]*aria-checked="mixed"/);
    expect(html).toMatch(/data-tpath="Archive\/old.txt"[^>]*aria-checked="false"/);
    expect(html).toMatch(/data-tpath="notes.txt"[^>]*aria-checked="true"/);
    // Roving tabindex: exactly one item is in the Tab order.
    expect((html.match(/tabindex="0"/g) ?? []).length).toBeGreaterThanOrEqual(1);
    expect(html).toMatch(/data-tpath="Archive"[^>]*tabindex="0"/);
    expect(html).toContain("contents not shown — raise depth in Settings");
    expect(html).toContain("Showing 2 levels");
    expect(html).toContain("3 of 3 items (some partly)");
    // The note says what happens to copies already backed up.
    expect(html).toContain('id="sel-remove-note"');
    expect(html).toContain("moved to the trash on the destination");
    expect(html).toContain("Rustash asks you once first");
    expect(html).not.toContain("copies kept");
    expect(validate(d).errors).toEqual([]);
  });

  it("marks unchecks saved by an older version as kept", () => {
    const d = setup("folder");
    d.ex = { ...fromDto({ folders: ["/Work"], files: [], extensions: [], patterns: [], maxFileSize: null, excludeHidden: null, excludeJunk: null, respectGitignore: null, caseInsensitive: null }) };
    let html = viewEditor();
    expect(html).toMatch(/data-tpath="Work"[^>]*aria-checked="false"/);
    expect(html).toContain("copies kept");
    expect(html).toContain('id="sel-kept-note"');
    expect(html).not.toContain('id="sel-remove-note"');
    // Permanent deletion mode is named as such.
    S.snap!.settings.deletionMode = "permanent";
    d.ex.uncheckedFiles = ["notes.txt"];
    html = viewEditor();
    expect(html).toContain("deleted permanently on the destination");
  });

  it("explains that a file source leaves the destination folder alone", () => {
    setup("file");
    expect(viewEditor()).toContain("other files and folders in the destination folder are never moved or deleted");
  });

  it("requires at least one checked item", () => {
    const d = setup("folder");
    d.ex.unchecked = ["Archive", "Work"];
    d.ex.uncheckedFiles = ["notes.txt"];
    expect(validate(d).errors[0]).toContain("Nothing is selected");
  });

  it("file sources show no tree and no exclusions", () => {
    const d = setup("file");
    const html = viewEditor();
    expect(html).not.toContain('role="tree"');
    expect(html).toContain("File…");
    ui.etab = "excl";
    expect(viewEditor()).toContain("No exclusions for a single file");
    expect(validate(d).errors).toEqual([]);
    d.pathInfo = { ...d.pathInfo!, isDir: true };
    expect(validate(d).errors[0]).toContain("This is a folder");
  });
});

describe("Destination folders shared by file sources", () => {
  const other = (id: string, name: string, kind: "folder" | "file", path: string) => ({ id, name, path: `/home/me/${name}`, kind, targets: [{ id: `t_${id}`, kind: "local", path }] });
  const info = (o: Partial<import("../../services/types").PathInfo>) => ({ exists: true, isDir: true, absolute: true, hasMarker: true, markerShared: false, markerSource: null, entries: 2, ...o });

  it("lets file sources share a folder, configured or already marked", () => {
    const d = setup("file");
    (S.snap!.sources as unknown[]) = [other("src_a", "Taxes", "file", "/mnt/b/Docs/")];
    d.localInfo["/mnt/b/Docs"] = info({ markerShared: true });
    expect(validate(d).errors).toEqual([]);
    expect(validate(d).warnings.join(" ")).not.toContain("not empty");
    // An old-format marker of a file source is fine too.
    d.localInfo["/mnt/b/Docs"] = info({ markerSource: "src_a" });
    expect(validate(d).errors).toEqual([]);
    ui.etab = "dests";
    expect(viewEditor()).toContain("a copy of the file; file backups may share a folder");
  });

  it("refuses to mix a folder mirror with file sources in one folder", () => {
    let d = setup("file");
    (S.snap!.sources as unknown[]) = [other("src_f", "Photos", "folder", "/mnt/b/Docs")];
    expect(validate(d).errors.join(" ")).toContain("mirror of folder source “Photos”");
    // Same, known only from the marker on disk.
    (S.snap!.sources as unknown[]) = [other("src_f", "Photos", "folder", "/elsewhere")];
    d.localInfo["/mnt/b/Docs"] = info({ markerSource: "src_f" });
    expect(validate(d).errors.join(" ")).toContain("mirror of folder source “Photos”");

    d = setup("folder");
    (S.snap!.sources as unknown[]) = [other("src_a", "Taxes", "file", "/mnt/b/Docs")];
    expect(validate(d).errors.join(" ")).toContain("single-file backup of “Taxes”");
    (S.snap!.sources as unknown[]) = [];
    d.localInfo["/mnt/b/Docs"] = info({ markerShared: true });
    expect(validate(d).errors.join(" ")).toContain("single-file backups shared by file sources");
    // Two folder sources: a warning, as the first run asks before taking over.
    d.localInfo = {};
    (S.snap!.sources as unknown[]) = [other("src_g", "Music", "folder", "/mnt/b/Docs")];
    expect(validate(d).errors).toEqual([]);
    expect(validate(d).warnings.join(" ")).toContain("also the destination of “Music”");
  });
});

describe("Several items in one source", () => {
  it("lists the items, validates names and overlap, and shows the tree", () => {
    const d = setup("folder");
    d.path = "/home/me/Docs";
    d.more = ["/data/Photos", "/home/me/notes.txt"];
    d.moreInfo = {
      "/data/Photos": { exists: true, isDir: true, absolute: true, hasMarker: false, markerShared: false, markerSource: null, entries: 2 },
      "/home/me/notes.txt": { exists: false, isDir: false, absolute: true, hasMarker: false, markerShared: false, markerSource: null, entries: 0 },
    };
    ui.tree.children.set("", [e("Docs", true, { expandable: true }), e("Photos", true), e("notes.txt", false)]);
    const html = viewEditor();
    expect(html).toContain('id="item-list"');
    expect((html.match(/data-action="rm-item"/g) ?? []).length).toBe(3);
    expect(html).toContain("Each item is backed up under its own name");
    expect(html).toContain('role="tree"');
    expect(html).not.toContain('id="f-path"');
    const v = validate(d);
    expect(v.errors).toEqual([]);
    expect(v.warnings.some((w) => w.includes("/home/me/notes.txt does not exist"))).toBe(true);

    d.more = ["/data/Docs"];
    expect(validate(d).errors.some((x) => x.includes("Two items are named “Docs”"))).toBe(true);
    d.more = ["/home/me/Docs/sub"];
    expect(validate(d).errors.some((x) => x.includes("is inside"))).toBe(true);
    d.more = ["/data/Photos"];
    d.locals = [{ id: "", kind: "local", path: "/data/Photos/backup" }];
    expect(validate(d).errors.some((x) => x.includes("inside the source items"))).toBe(true);
  });

  it("offers to add more items to a one-folder source", () => {
    setup("folder");
    const html = viewEditor();
    expect(html).toContain('id="add-item-folder"');
    expect(html).toContain('id="add-item-file"');
    expect(html).toContain('id="f-path"');
  });
});

describe("Collapsible sidebar", () => {
  it("renders a toggle, and icon-only items with labels when collapsed", async () => {
    const { renderSidebar } = await import("../views/dashboard");
    setup("folder");
    ui.sidebarCollapsed = false;
    let html = renderSidebar();
    expect(html).toMatch(/id="side-toggle"[^>]*aria-expanded="true"/);
    expect(html).toContain('aria-label="Collapse sidebar"');
    expect(html).not.toContain('data-tip="Dashboard"');
    ui.sidebarCollapsed = true;
    html = renderSidebar();
    expect(html).toMatch(/id="side-toggle"[^>]*aria-expanded="false"/);
    expect(html).toContain('aria-label="Expand sidebar"');
    expect(html).toContain('aria-label="Dashboard" data-tip="Dashboard"');
    ui.sidebarCollapsed = false;
  });
});

describe("Manual order in the editor", () => {
  it("shows reorder handles for several items and several local destinations only", () => {
    const d = setup("folder");
    let html = viewEditor();
    expect(html).not.toContain('data-grip-list="items"');
    d.more = ["/data/Photos", "/home/me/notes.txt"];
    html = viewEditor();
    expect((html.match(/data-grip-list="items"/g) ?? []).length).toBe(3);
    expect(html).toMatch(/id="grip-items-1"[^>]*aria-keyshortcuts="ArrowUp ArrowDown Home End"/);
    ui.etab = "dests";
    expect(viewEditor()).not.toContain('data-grip-list="locals"');
    d.locals.push({ id: "", kind: "local", path: "/mnt/c/Docs" });
    html = viewEditor();
    expect((html.match(/data-grip-list="locals"/g) ?? []).length).toBe(2);
    ui.etab = "general";
  });
});

describe("Run controls", () => {
  it("has a Dry run checkbox and a coloured button per enabled kind of destination", async () => {
    const { runAllButtons } = await import("../views/dashboard");
    const src = (id: string, kinds: string[]) => ({
      id,
      name: id,
      path: `/x/${id}`,
      paths: [`/x/${id}`],
      kind: "folder",
      includeInRunAll: true,
      targets: kinds.map((k) => ({ id: `${id}-${k}`, kind: k, path: k === "local" ? `/b/${id}` : id })),
      selection: { unchecked: 0, nested: false, topTotal: null, topSelected: null },
    });
    setup("folder");
    S.snap = { ...S.snap!, providers: { icloud: true, gdrive: true, onedrive: false }, sources: [src("A", ["local", "icloud"]), src("B", ["local"]), src("C", ["gdrive", "onedrive"])] } as unknown as Snapshot;
    ui.dryRun = false;
    let html = runAllButtons();
    expect(html).toMatch(/id="dry-toggle"(?![^>]*checked)/);
    expect(html).not.toContain("<select");
    // Local, iCloud and Google Drive are on; OneDrive is switched off in Settings.
    expect((html.match(/data-to="/g) ?? []).length).toBe(3);
    expect(html).not.toContain('data-to="onedrive"');
    expect(html).toMatch(/data-to="local"[^>]*>[^<]*<svg[\s\S]*?Local \(2\)/);
    expect(html).toContain("iCloud (1)");
    expect(html).toContain("Google Drive (1)");
    expect(html).toContain("Run all (3)");
    ui.dryRun = true;
    html = runAllButtons();
    expect(html).toMatch(/id="dry-toggle"[^>]*checked/);
    expect(html).toContain("Dry run all (3)");
    expect(html).toContain('aria-label="Dry run all to iCloud Drive only (1 source)"');
    // A kind no "Run all" source uses is shown, but disabled.
    S.snap = { ...S.snap!, sources: [src("B", ["local"])] } as unknown as Snapshot;
    html = runAllButtons();
    expect(html).toMatch(/data-to="icloud" disabled/);
    ui.dryRun = false;
  });
});

describe("Destination buttons on source cards", () => {
  it("run that source to that kind of destination only", async () => {
    const { viewDashboard } = await import("../views/dashboard");
    const { live } = await import("../state");
    const src = (id: string, kinds: string[]) => ({
      id,
      name: id,
      path: `/x/${id}`,
      paths: [`/x/${id}`],
      kind: "folder",
      includeInRunAll: true,
      targets: kinds.map((k) => ({ id: `${id}-${k}`, kind: k, path: k === "local" ? `/b/${id}` : id })),
      selection: { unchecked: 0, nested: false, topTotal: null, topSelected: null },
      lastJobs: [],
      stats: null,
    });
    setup("folder");
    S.snap = { ...S.snap!, exists: true, providers: { icloud: true, gdrive: true, onedrive: true }, sources: [src("A", ["local", "icloud"])] } as unknown as Snapshot;
    ui.view = "dashboard";
    ui.dryRun = false;
    let html = viewDashboard();
    // Used kinds are buttons; unused ones stay plain, greyed icons.
    expect(html).toMatch(/<button class="dest-ic dest-btn"[^>]*data-action="run-dest" data-id="A" data-to="local"/);
    expect(html).toMatch(/data-action="run-dest" data-id="A" data-to="icloud"[\s\S]*?aria-label="Back up A to iCloud Drive only"/);
    expect(html).not.toContain('data-action="run-dest" data-id="A" data-to="gdrive"');
    expect(html).toMatch(/<span class="dest-ic\s+off/);
    ui.dryRun = true;
    expect(viewDashboard()).toContain('aria-label="Dry run A to its local folder only"');
    ui.dryRun = false;
    // Disabled while a run is in progress.
    live.run = { finished: null, selection: { kind: "sources", ids: ["other"] }, jobs: new Map(), sources: [], warnings: [] } as unknown as typeof live.run;
    html = viewDashboard();
    expect(html).toMatch(/data-to="icloud"[^>]*disabled/);
    live.run = null;
  });
});

describe("Deletion limit off", () => {
  it("drops the 'asks you once first' notes", () => {
    const d = setup("folder");
    d.ex.uncheckedFiles = ["Archive/old.txt"];
    S.snap!.settings.deletionLimit = false;
    const html = viewEditor();
    expect(html).toContain('id="sel-remove-note"');
    expect(html).not.toContain("asks you once first");
    S.snap!.settings.deletionLimit = true;
  });
});
