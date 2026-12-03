import { beforeEach, describe, expect, it } from "vitest";
import type { AccountView, Snapshot, TargetDto } from "../../services/types";
import { newSourceDraft } from "../exclusions";
import { S, cloudPathError, runnableTargets, signedIn, type Draft } from "../state";
import { validate } from "../views/editor";

function acct(kind: AccountView["kind"], state: AccountView["state"]): AccountView {
  return {
    kind,
    name: kind,
    enabled: true,
    state,
    configured: true,
    notConfiguredReason: null,
    account: state === "signed_out" ? null : "tester@example.com",
    displayName: null,
    signedInAt: null,
    quotaUsed: null,
    quotaTotal: null,
    quotaAt: null,
    lastError: null,
    trust: null,
  };
}

const off = () => ({ on: false, id: "", path: "" });

function draft(over: Partial<Draft> = {}): Draft {
  return {
    id: "",
    name: "Docs",
    path: "/home/me/Docs",
    include: true,
    locals: [],
    localOn: false,
    clouds: { icloud: off(), gdrive: off(), onedrive: off() },
    ex: newSourceDraft(),
    pathInfo: null,
    localInfo: {},
    saving: false,
    ...over,
  };
}

beforeEach(() => {
  S.snap = { providers: { icloud: true, gdrive: true, onedrive: false }, sources: [] } as unknown as Snapshot;
  S.accounts = {
    vault: { exists: true, unlocked: true, keyringSlot: true, passphraseSlot: false, keyringAvailable: true, keyringHasKey: true, keyringName: "Secret Service", error: null },
    accounts: [acct("gdrive", "signed_in"), acct("onedrive", "signed_out"), acct("icloud", "signed_out")],
  };
});

describe("cloud destinations", () => {
  it("validates cloud folder paths", () => {
    expect(cloudPathError("Rustash/Docs")).toBeNull();
    expect(cloudPathError("")).toMatch(/folder name/);
    expect(cloudPathError("/abs")).toMatch(/leading slash/);
    expect(cloudPathError("C:/x")).toMatch(/leading slash/);
    expect(cloudPathError("a/../b")).toMatch(/\.\./);
  });

  it("runs every enabled cloud provider, iCloud included", () => {
    const t = (kind: TargetDto["kind"]): TargetDto => ({ id: kind, kind, path: "x" });
    const kinds = runnableTargets({ targets: [t("local"), t("gdrive"), t("onedrive"), t("icloud")] }).map((x) => x.kind);
    expect(kinds).toEqual(["local", "gdrive", "icloud"]); // onedrive is switched off in this snapshot
  });

  it("an iCloud destination validates and warns until signed in", () => {
    const d = draft({ clouds: { icloud: { on: true, id: "", path: "Rustash/Docs" }, gdrive: off(), onedrive: off() } });
    const v = validate(d);
    expect(v.errors).toEqual([]);
    expect(v.warnings.join()).toMatch(/iCloud Drive is not signed in/);
    S.accounts!.accounts[2] = acct("icloud", "needs_reauth");
    expect(validate(d).warnings.join()).toMatch(/iCloud Drive needs you to sign in again|re-verify/);
  });

  it("knows who is signed in", () => {
    expect(signedIn("gdrive")).toBe(true);
    expect(signedIn("onedrive")).toBe(false);
    S.accounts!.accounts[0] = acct("gdrive", "needs_reauth");
    expect(signedIn("gdrive")).toBe(true);
  });

  it("a cloud destination counts as a destination and its path is checked", () => {
    expect(validate(draft()).errors).toContain("Select at least one destination");
    const ok = draft({ clouds: { icloud: off(), gdrive: { on: true, id: "", path: "Rustash/Docs" }, onedrive: { on: false, id: "", path: "" } } });
    expect(validate(ok).errors).toEqual([]);
    const bad = draft({ clouds: { icloud: off(), gdrive: { on: true, id: "", path: "../up" }, onedrive: { on: false, id: "", path: "" } } });
    expect(validate(bad).errors.join()).toMatch(/Google Drive: The folder path cannot contain/);
  });

  it("warns when the account is not signed in", () => {
    S.snap = { providers: { icloud: true, gdrive: true, onedrive: true }, sources: [] } as unknown as Snapshot;
    const d = draft({ clouds: { icloud: off(), gdrive: { on: false, id: "", path: "" }, onedrive: { on: true, id: "", path: "Docs" } } });
    const v = validate(d);
    expect(v.errors).toEqual([]);
    expect(v.warnings.join()).toMatch(/OneDrive is not signed in/);
  });

  it("a disabled provider's destination does not count", () => {
    const d = draft({ clouds: { icloud: off(), gdrive: { on: false, id: "", path: "" }, onedrive: { on: true, id: "", path: "Docs" } } });
    expect(validate(d).errors).toContain("Select at least one destination");
  });
});
