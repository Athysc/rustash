import { describe, expect, it } from "vitest";
import { EXIT_CODES, cliArgs, oneLiner, quote, snippet, type AutoOpts } from "../snippets";

const base: AutoOpts = { shell: "bash", target: "all", dry: false, quiet: false, output: "human", noProgress: false, verbose: false, yes: false };

describe("automation snippets", () => {
  it("uses the real CLI flags", () => {
    expect(cliArgs(base)).toEqual(["run"]);
    expect(cliArgs({ ...base, target: "every" })).toEqual(["run", "--all-sources"]);
    expect(cliArgs({ ...base, target: { name: "My Docs" }, dry: true, output: "ndjson", noProgress: true, quiet: true, verbose: true, yes: true })).toEqual([
      "run",
      "--source",
      "My Docs",
      "--dry-run",
      "--output",
      "ndjson",
      "--no-progress",
      "--quiet",
      "--verbose",
      "--yes",
    ]);
  });

  it("quotes per shell", () => {
    expect(quote("bash", "plain-name")).toBe("plain-name");
    expect(quote("bash", "it's")).toBe("'it'\\''s'");
    expect(quote("pwsh", "it's")).toBe("'it''s'");
    expect(quote("cmd", 'a "b"')).toBe('"a ""b"""');
    expect(quote("fish", "it's")).toBe("'it\\'s'");
  });

  it("calls a program path with spaces correctly", () => {
    expect(oneLiner({ ...base, shell: "pwsh", target: { name: "Docs" } }, "C:\\Program Files\\Rustash\\rustash.exe")).toBe(
      "& 'C:\\Program Files\\Rustash\\rustash.exe' run --source Docs",
    );
    expect(oneLiner({ ...base, target: { name: "My Docs" } }, "rustash")).toBe("rustash run --source 'My Docs'");
  });

  it("scripts branch on the documented exit codes", () => {
    const codes = EXIT_CODES.map(([c]) => c);
    expect(codes).toEqual([0, 1, 2, 3, 4, 5, 6, 130]);
    for (const shell of ["bash", "fish", "pwsh", "cmd"] as const) {
      const s = snippet({ ...base, shell }, "rustash");
      expect(s).toContain("rustash run");
      for (const c of [0, 4, 5, 6]) expect(s).toMatch(new RegExp(`\\b${c}\\b`));
    }
    expect(snippet({ ...base, output: "json" }, "rustash")).toContain("${PIPESTATUS[0]}");
  });
});
