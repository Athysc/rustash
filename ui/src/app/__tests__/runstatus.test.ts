import { describe, expect, it } from "vitest";
import type { JobView, RunView } from "../state";
import { STALL_SECS, statusLine } from "../views/activity";

const T0 = 1_000_000;

function run(over: Partial<RunView> = {}): RunView {
  return {
    dry: false,
    selection: { kind: "runAll" },
    label: "Run all",
    started: T0,
    finished: null,
    runId: 2,
    sources: [{ name: "Notes", path: "/home/u/notes", scanning: false, scanFiles: 0, scanned: { files: 1784, bytes: 1, excluded: 0 }, guard: null, locked: null }],
    jobs: new Map(),
    confirm: null,
    answered: null,
    cancelling: false,
    report: null,
    error: null,
    warnings: [],
    lastEvent: T0,
    activeJob: null,
    stall: null,
    thenDry: null,
    ...over,
  } as RunView;
}

function job(n: number, over: Partial<JobView>): JobView {
  return {
    job: n,
    source: "Notes",
    target: `t${n}`,
    kind: "local",
    location: "",
    stats: { copy: 340, update: 0, trash_files: 0, bytes: 0 } as JobView["stats"],
    tripped: null,
    skipped: null,
    filesTotal: 340,
    bytesTotal: 0,
    filesDone: 0,
    bytesDone: 0,
    current: null,
    phase: null,
    phaseCount: null,
    foldersDone: 0,
    trashing: false,
    samples: null,
    speed: 0,
    lastSample: null,
    done: null,
    ...over,
  };
}

function withJobs(r: RunView, ...jobs: JobView[]): RunView {
  for (const j of jobs) r.jobs.set(j.job, j);
  return r;
}

describe("run status bar", () => {
  it("says what the active destination is doing, and who waits for it", () => {
    const r = withJobs(
      run({ activeJob: 2 }),
      job(0, { location: "/mnt/a", done: { status: "ok" } as JobView["done"] }),
      job(2, { kind: "icloud", location: "iCloud Drive/Rustash/notes", phase: "folders", phaseCount: 283, foldersDone: 12, started: true }),
      job(3, { kind: "icloud", location: "iCloud Drive/Rustash/pics" }),
    );
    const st = statusLine(r, T0 + 5_000);
    expect(st.tone).toBe("");
    expect(st.text).toBe("Creating empty folders on iCloud Drive: 12 of 283 · iCloud makes them one at a time · next: iCloud Drive");
  });

  it("names the destinations running side by side", () => {
    const r = withJobs(
      // The latest event came from Google Drive; the line still leads with the first job.
      run({ activeJob: 3 }),
      job(1, { location: "/mnt/a", filesDone: 10, started: true }),
      job(2, { kind: "icloud", location: "iCloud Drive/x", filesDone: 3, started: true }),
      job(3, { kind: "gdrive", location: "Google Drive/x", filesDone: 7, started: true }),
      job(4, { kind: "gdrive", location: "Google Drive/y" }),
    );
    expect(statusLine(r, T0).text).toBe("Copying to /mnt/a: 10/340 files · also: iCloud Drive, Google Drive · next: Google Drive");
    r.jobs.get(1)!.done = { status: "ok" } as JobView["done"];
    expect(statusLine(r, T0).text).toBe("Uploading to iCloud Drive: 3/340 files · also: Google Drive · next: Google Drive");
    r.stall = { job: 3, detail: [] };
    expect(statusLine(r, T0 + 45_000).text.startsWith("Waiting for Google Drive — no progress")).toBe(true);
  });

  it("shows upload counts and speed once files move", () => {
    const r = withJobs(run({ activeJob: 2 }), job(2, { kind: "icloud", location: "iCloud Drive/x", filesDone: 12, speed: 4_100_000 }));
    expect(statusLine(r, T0).text).toBe("Uploading to iCloud Drive: 12/340 files, 4.1 MB/s");
  });

  it("names the connecting and listing steps", () => {
    const r = withJobs(run({ activeJob: 3 }), job(3, { kind: "gdrive", location: "Google Drive/x", phase: "connecting" }));
    expect(statusLine(r, T0).text).toBe("Connecting to Google Drive (checking the sign-in)…");
    r.jobs.get(3)!.phase = "listing";
    expect(statusLine(r, T0).text).toBe("Reading what is already in Google Drive/x…");
  });

  it("calls Google Drive's folder step after the uploads the empty folders", () => {
    const r = withJobs(run({ activeJob: 3 }), job(3, { kind: "gdrive", location: "Google Drive/x", phase: "folders", phaseCount: 10, foldersDone: 4, started: true }));
    expect(statusLine(r, T0).text).toBe("Creating empty folders on Google Drive: 4 of 10");
    r.jobs.get(3)!.kind = "onedrive";
    expect(statusLine(r, T0).text).toBe("Creating folders on OneDrive: 4 of 10");
  });

  it("warns after a silence, with the backend's latest detail", () => {
    const r = withJobs(run({ activeJob: 2 }), job(2, { kind: "icloud", location: "iCloud Drive/x", phase: "folders", phaseCount: 5 }));
    expect(statusLine(r, T0 + (STALL_SECS - 1) * 1000).tone).toBe("");
    const quiet = statusLine(r, T0 + 45_000);
    expect(quiet.tone).toBe("warn");
    expect(quiet.text.startsWith("Waiting for iCloud Drive — no progress for 45s · Creating empty folders")).toBe(true);
    r.stall = { job: 2, detail: ["rclone error: 503 Service Unavailable"] };
    const st = statusLine(r, T0 + 50_000);
    expect(st.text.endsWith("· rclone error: 503 Service Unavailable")).toBe(true);
    expect(st.title).toContain("503");
  });

  it("does not call waiting for the user's answer a stall", () => {
    const r = run({ confirm: [], answered: null, lastEvent: T0 });
    expect(statusLine(r, T0 + 600_000)).toMatchObject({ text: "Waiting for you to confirm deletions…", tone: "warn" });
  });

  it("scanning, planning, finished and failed runs", () => {
    const r = run({ sources: [{ name: "Notes", path: "/n", scanning: true, scanFiles: 1200, scanned: null, guard: null, locked: null }] });
    expect(statusLine(r, T0).text).toBe("Scanning Notes… 1,200 files");
    expect(statusLine(run(), T0).text).toBe("Planning…");
    expect(statusLine(run({ error: "no sources to run" })).tone).toBe("err");
    const done = run({
      finished: T0 + 65_000,
      report: { cancelled: false, targets: [{ status: "unavailable", kind: "icloud", location: "iCloud Drive/x", message: "the iCloud helper is not reachable" }] } as unknown as RunView["report"],
    });
    expect(statusLine(done)).toMatchObject({ tone: "err", text: "Finished in 1m 05s with problems · iCloud Drive: the iCloud helper is not reachable" });
  });
});
