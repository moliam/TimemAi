import { describe, expect, it } from "vitest";
import { planAccessSave, rebaseAccessDraft, draftFrom, generalConnection, canSubmit, feishuState, runningSplit, isAppIdShape, notReadyMessageKey, probeMessageKey, projectedBindings, resolveAppId, sameProfiles, toggleProfile, type ExternalAccessProfile, type ExternalAccessProjection, type FeishuProbeResult } from "../src/external_access";
import { getLocale, setLocale, t } from "../src/i18n";

const profiles: ExternalAccessProfile[] = [
  { name: "team-a", app_id: "cli_aaaa", ready: true },
  { name: "team-b", app_id: "cli_shared", ready: true },
  { name: "team-c", app_id: "cli_shared", ready: false },
];
const projection = (overrides: Partial<ExternalAccessProjection> = {}): ExternalAccessProjection => ({
  general_enabled: null, feishu_profile: null, feishu_running: false, api_available: false, profiles, ...overrides,
});
const bound = (...names: string[]): Partial<ExternalAccessProjection> => ({
  feishu_profile: names[0] ?? null,
  feishu_running: false,
  feishu_bindings: names.map(profile => ({ profile, app_id: `cli_${profile}`, running: false, error: null })),
});

describe("external access binding list", () => {
  it("reads the list from an older Host that only sends the single fields", () => {
    expect(projectedBindings(projection())).toEqual([]);
    expect(projectedBindings(projection({ feishu_profile: "team-a", feishu_running: true, feishu_error: "feishu_app_in_use" }))).toEqual([
      { profile: "team-a", running: true, error: "feishu_app_in_use" },
    ]);
    expect(draftFrom(projection(bound("team-a", "team-b")))).toEqual({ general_enabled: null, feishu_profiles: ["team-a", "team-b"] });
  });
  it("toggles profiles in place without reordering the others", () => {
    expect(toggleProfile(["team-a", "team-b"], "team-c", true)).toEqual(["team-a", "team-b", "team-c"]);
    expect(toggleProfile(["team-a", "team-b"], "team-a", false)).toEqual(["team-b"]);
    expect(toggleProfile(["team-a"], "team-a", true)).toEqual(["team-a"]);
    expect(toggleProfile([], "x", false)).toEqual([]);
    expect(sameProfiles(["a", "b"], ["b", "a"])).toBe(false);
  });
});

describe("external access submit rules", () => {
  it("keeps Save disabled when the draft equals the saved projection, running or not", () => {
    expect(canSubmit({ general_enabled: null, feishu_profiles: [] }, projection())).toEqual({ edited: false });
    expect(canSubmit({ general_enabled: true, feishu_profiles: ["team-a"] }, projection({ general_enabled: true, feishu_profile: "team-a", feishu_running: true, feishu_bindings: [{ profile: "team-a", running: true, error: null }] }))).toEqual({ edited: false });
    // Saving never reconnects: a saved binding that is not running is connected
    // by its own explicit action, so an unchanged draft stays unsubmittable.
    const saved = projection({ ...bound("team-a", "team-b") });
    expect(feishuState(saved)).toBe("saved");
    expect(canSubmit({ general_enabled: null, feishu_profiles: ["team-a", "team-b"] }, saved)).toEqual({ edited: false });
    expect(canSubmit({ general_enabled: null, feishu_profiles: ["team-a"] }, saved)).toEqual({ edited: true });
    expect(canSubmit({ general_enabled: true, feishu_profiles: ["team-a", "team-b"] }, saved)).toEqual({ edited: true });
  });
  it("treats order as part of the saved list", () => {
    const saved = projection({ ...bound("team-a", "team-b") });
    expect(canSubmit({ general_enabled: null, feishu_profiles: ["team-b", "team-a"] }, saved).edited).toBe(true);
  });
  it("has nothing to submit when nothing is saved", () => {
    expect(canSubmit({ general_enabled: null, feishu_profiles: [] }, projection({ general_enabled: null }))).toEqual({ edited: false });
  });
  it("reports listening when at least one binding runs and still has nothing to submit while another is down", () => {
    const mixed = projection({ feishu_profile: "team-a", feishu_running: true, feishu_bindings: [{ profile: "team-a", running: true, error: null }, { profile: "team-b", running: false, error: null }] });
    expect(feishuState(mixed)).toBe("listening");
    // The down binding is connected by its own Connect action, never by Save.
    expect(canSubmit({ general_enabled: null, feishu_profiles: ["team-a", "team-b"] }, mixed)).toEqual({ edited: false });
    expect(runningSplit(mixed)).toEqual({ saved: 2, running: 1, notRunning: 1 });
    // The notice counts only what is still not running, never the total.
    const mostly = projection({ feishu_bindings: [
      { profile: "team-a", running: true, error: null }, { profile: "team-b", running: true, error: null }, { profile: "team-c", running: false, error: null }] });
    expect(runningSplit(mostly)).toEqual({ saved: 3, running: 2, notRunning: 1 });
    // Boundaries: nothing saved, none running and all running never reach the partial notice.
    expect(runningSplit(projection({ feishu_bindings: [] })).notRunning).toBe(0);
    expect(runningSplit(projection({ feishu_bindings: [{ profile: "team-a", running: false, error: null }] }))).toEqual({ saved: 1, running: 0, notRunning: 1 });
    expect(runningSplit(projection({ feishu_bindings: [{ profile: "team-a", running: true, error: null }] }))).toEqual({ saved: 1, running: 1, notRunning: 0 });
  });
});

describe("external access App ID resolution", () => {
  it("accepts only the cli_ shape", () => {
    expect(isAppIdShape("cli_a1B2")).toBe(true);
    expect(isAppIdShape(" cli_a1B2 ")).toBe(true);
    expect(isAppIdShape("cli_")).toBe(false);
    expect(isAppIdShape("cli_a-b")).toBe(false);
    expect(isAppIdShape("app_xxx")).toBe(false);
  });
  it("selects a profile on a unique exact match, asks for a choice on ambiguity, and reports unknown", () => {
    expect(resolveAppId("", profiles)).toBeNull();
    expect(resolveAppId("cli_aaaa", profiles)).toEqual({ kind: "profile", name: "team-a" });
    expect(resolveAppId(" cli_aaaa ", profiles)).toEqual({ kind: "profile", name: "team-a" });
    expect(resolveAppId("cli_shared", profiles)).toEqual({ kind: "ambiguous", names: ["team-b", "team-c"] });
    expect(resolveAppId("cli_AAAA", profiles)).toEqual({ kind: "unknown" });
    expect(resolveAppId("cli_missing", profiles)).toEqual({ kind: "unknown" });
  });
});

describe("external access probe result mapping", () => {
  const cases: [FeishuProbeResult, string, string][] = [
    [{ status: "ready", profile: { name: "a", app_id: "cli_a", ready: true } }, "externalAccess.feishuProbeReady", "配置检测通过：a。"],
    [{ status: "unauthenticated", reason: "feishu_profile_not_authenticated", hint: "login" }, "externalAccess.feishuProbeUnauthenticated", "Lark CLI 还没有登录这个机器人"],
    [{ status: "unavailable", reason: "feishu_subscription_unavailable", hint: "bot_event_subscription" }, "externalAccess.feishuProbeUnavailable", "还没有开通消息接收能力"],
    [{ status: "unavailable", reason: "feishu_profile_mismatch", hint: "recreate_profile" }, "externalAccess.feishuProbeMismatch", "本机配置与这个 App ID 不一致"],
    [{ status: "not_found", reason: "feishu_profile_not_found", hint: "create_profile" }, "externalAccess.feishuProbeNotFound", "本机还没有这个机器人的配置"],
    [{ status: "ambiguous", reason: "feishu_profile_ambiguous", hint: "choose_profile" }, "externalAccess.feishuProbeAmbiguous", "多个配置使用这个 App ID"],
    [{ status: "failed", reason: "feishu_app_id_invalid", hint: "invalid" }, "externalAccess.feishuProbeInvalid", "App ID 格式不对"],
    [{ status: "failed", reason: "feishu_cli_unavailable", hint: "cli" }, "externalAccess.feishuProbeCliUnavailable", "没有安装 Lark CLI"],
    [{ status: "failed", reason: "feishu_cli_timeout", hint: "cli" }, "externalAccess.feishuProbeFailed", "检测没有完成"],
  ];
  it("maps every Host machine code to non-technical copy in both locales", () => {
    setLocale("zh");
    for (const [result, key, fragment] of cases) {
      const text = t(probeMessageKey(result), result.status === "ready" ? { name: result.profile.name } : undefined);
      expect(probeMessageKey(result)).toBe(key);
      expect(text).toContain(fragment);
    }
    setLocale("en");
    for (const [result] of cases) expect(t(probeMessageKey(result), result.status === "ready" ? { name: result.profile.name } : undefined)).not.toMatch(/^externalAccess\./);
  });
  it("explains why a discovered bot cannot be selected", () => {
    const lapsed = { name: "team-c", app_id: "cli_shared", ready: false };
    expect(notReadyMessageKey({ ...lapsed, token_status: "needs_refresh" })).toBe("externalAccess.feishuNotReadyRefreshFailed");
    expect(notReadyMessageKey({ ...lapsed, token_status: null })).toBe("externalAccess.feishuNotReadyLoginRequired");
    expect(notReadyMessageKey(lapsed)).toBe("externalAccess.feishuNotReadyLoginRequired");
    setLocale("en");
    expect(t(notReadyMessageKey({ ...lapsed, token_status: "needs_refresh" }))).toContain("lark-cli auth login");
  });
  it("keeps every guidance sentence free of internal jargon", () => {
    setLocale("zh");
    const guidance = [
      "externalAccess.feishuProbeUnauthenticated", "externalAccess.feishuProbeUnavailable", "externalAccess.feishuProbeNotFound",
      "externalAccess.feishuProbeCliUnavailable", "externalAccess.feishuAskAgentPrompt", "externalAccess.feishuConnectNewHint",
      "externalAccess.feishuNotReadyRefreshFailed", "externalAccess.feishuNotReadyLoginRequired",
    ].map(key => t(key as never));
    for (const sentence of guidance) {
      for (const jargon of ["profile", "guidance", "scoped", "gateway", "token", "MEM"]) expect(sentence.toLowerCase()).not.toContain(jargon);
    }
  });
});

describe("external access copy", () => {
  it("states the inherited Host effect in both locales", () => {
    setLocale("zh");
    expect(t("externalAccess.generalInherit", { state: t("externalAccess.generalOff") })).toBe("跟随 Host 设置（当前：拒绝）");
    setLocale("en");
    expect(getLocale()).toBe("en");
    expect(t("externalAccess.generalInherit", { state: t("externalAccess.generalOn") })).toBe("Follow Host setting (currently: Allowed)");
  });
});


describe("shareable connection details", () => {
  const metadata = { api_path: "/api/agent/v1", agent_id: "agent/id", auth_mode: "webui_token" as const, scoped: true };
  it("uses the current origin and encodes the Agent path segment without any credential", () => {
    expect(generalConnection(projection({ ...metadata, general_enabled: true }), "https://example.test:9443")).toEqual({
      base: "https://example.test:9443/api/agent/v1", agent_id: "agent/id", auth_mode: "webui_token", scoped: true,
      requests: "https://example.test:9443/api/agent/v1/sessions/agent%2Fid/requests",
    });
  });
  it("hides off and unknown projections and preserves inherited legacy mode", () => {
    const origin = "http://localhost:13764";
    expect(generalConnection(projection({ ...metadata, general_enabled: false, api_available: true }), origin)).toBeNull();
    expect(generalConnection(projection(metadata), origin)).toBeNull();
    expect(generalConnection(projection({ general_enabled: true }), origin)).toBeNull();
    expect(generalConnection(projection({ ...metadata, api_available: true, scoped: false, auth_mode: "loopback" }), origin)?.scoped).toBe(false);
  });
});

// ---- Feishu group scope: private, scalar and explicit ID sets ----
import { bindingScope, groupSelectionState, readFeishuGroupPage, scopeFromSelection, groupListMessageKey, groupSaveMessageKey, isGroupListFailure, savedScopes, sameScope, scopeChanges, wireScope, validFeishuGroupId, type ExternalAccessBinding } from "../src/external_access";

const binding = (profile: string, scope?: ExternalAccessBinding["scope"], running = false): ExternalAccessBinding => ({ profile, running, scope });
const scoped = (bindings: ExternalAccessBinding[], supported = true): ExternalAccessProjection => projection({ feishu_bindings: bindings, feishu_scopes_supported: supported });

describe("feishu scope wire helpers", () => {
  it("a binding without scope is private only, and the wire never carries the display name", () => {
    expect(bindingScope(binding("a"))).toEqual({ mode: "private_only" });
    expect(wireScope({ mode: "private_and_group", chat_id: "oc_1", group_name: "Ops" })).toEqual({ mode: "private_and_group", chat_id: "oc_1" });
    expect(savedScopes(scoped([binding("a"), binding("b", { mode: "private_and_group", chat_id: "oc_1", group_name: "Ops" })])))
      .toEqual([{ profile: "a", scope: { mode: "private_only" } }, { profile: "b", scope: { mode: "private_and_group", chat_id: "oc_1" } }]);
  });
  it("scope equality ignores the display name", () => {
    expect(sameScope({ mode: "private_and_group", chat_id: "oc_1", group_name: "A" }, { mode: "private_and_group", chat_id: "oc_1", group_name: "B" })).toBe(true);
    expect(sameScope({ mode: "private_and_group", chat_id: "oc_1" }, { mode: "private_and_group", chat_id: "oc_2" })).toBe(false);
    expect(sameScope(undefined, { mode: "private_only" })).toBe(true);
  });
  it("only changed scopes are sent; a group broadening or change needs the confirmation, narrowing never does", () => {
    const p = scoped([binding("a", { mode: "private_only" }, true), binding("b", { mode: "private_and_group", chat_id: "oc_1", group_name: "Old" }, true)]);
    expect(scopeChanges({}, p)).toEqual({ changes: [], blocked: false });
    // unchanged saved scopes are not a change
    expect(scopeChanges({ a: { scope: { mode: "private_only" }, confirmed: false }, b: { scope: { mode: "private_and_group", chat_id: "oc_1" }, confirmed: false } }, p)).toEqual({ changes: [], blocked: false });
    // narrowing a running group binding: sent without confirmation
    expect(scopeChanges({ b: { scope: { mode: "private_only" }, confirmed: false } }, p)).toEqual({ changes: [{ profile: "b", scope: { mode: "private_only" } }], blocked: false });
    // broadening without confirmation blocks; with confirmation carries confirm_group and no name
    expect(scopeChanges({ a: { scope: { mode: "private_and_group", chat_id: "oc_9", group_name: "New" }, confirmed: false } }, p)).toEqual({ changes: [], blocked: true });
    expect(scopeChanges({ a: { scope: { mode: "private_and_group", chat_id: "oc_9", group_name: "New" }, confirmed: true } }, p)).toEqual({ changes: [{ profile: "a", scope: { mode: "private_and_group", chat_id: "oc_9" }, confirm_group: true }], blocked: false });
    // group A → B on a running binding is a change needing a fresh confirmation
    expect(scopeChanges({ b: { scope: { mode: "private_and_group", chat_id: "oc_2" }, confirmed: false } }, p).blocked).toBe(true);
    expect(scopeChanges({ b: { scope: { mode: "private_and_group", chat_id: "oc_2" }, confirmed: true } }, p).changes[0]).toEqual({ profile: "b", scope: { mode: "private_and_group", chat_id: "oc_2" }, confirm_group: true });
  });
  it("consent is tied to a real selected group: a blank or control-character chat_id never becomes a change", () => {
    for (const id of ["", "  ", "oc_1\n", "oc_é", "oc_", "x", "oc_" + "x".repeat(129)]) expect(validFeishuGroupId(id)).toBe(false);
    expect(validFeishuGroupId("oc_1-A_")).toBe(true);
    const p = scoped([binding("a", { mode: "private_only" }, true)]);
    // even with the box ticked, a blank chat is blocked and nothing is emitted
    expect(scopeChanges({ a: { scope: { mode: "private_and_group", chat_id: "" }, confirmed: true } }, p)).toEqual({ changes: [], blocked: true });
    expect(scopeChanges({ a: { scope: { mode: "private_and_group", chat_id: "oc_1" }, confirmed: true } }, p).changes).toEqual([{ profile: "a", scope: { mode: "private_and_group", chat_id: "oc_1" }, confirm_group: true }]);
  });
  it("only retained bindings take part: an unticked binding's stale draft neither blocks Save nor produces a delta", () => {
    const p = scoped([binding("a", { mode: "private_only" }, true), binding("b", { mode: "private_only" }, true)]);
    const drafts = { a: { scope: { mode: "private_and_group", chat_id: "oc_1" }, confirmed: false } };
    expect(scopeChanges(drafts, p, ["a", "b"])).toEqual({ changes: [], blocked: true });
    expect(scopeChanges(drafts, p, ["b"])).toEqual({ changes: [], blocked: false });
    // without the retained list (older caller) every draft counts, as before
    expect(scopeChanges(drafts, p).blocked).toBe(true);
  });
  it("canonicalizes typed scopes for prior state, confirmation and scalar/multi changes", () => {
    const wide = { mode: "private_and_groups" as const, chat_ids: ["oc_z", "oc_A"], group_names: { oc_z: "Z" } };
    const p = scoped([binding("a", wide)]);
    expect(sameScope(wide, scopeFromSelection(new Map([["oc_A", "A"], ["oc_z", "Other name"]])))).toBe(true);
    expect(savedScopes(p)).toEqual([{ profile: "a", scope: { mode: "private_and_groups", chat_ids: ["oc_A", "oc_z"] } }]);
    expect(scopeChanges({ a: { scope: wide, confirmed: true } }, p)).toEqual({ changes: [], blocked: false });
    expect(scopeChanges({ a: { scope: scopeFromSelection(new Map([["oc_z", "Z"]])), confirmed: false } }, p)).toEqual({
      changes: [{ profile: "a", scope: { mode: "private_and_group", chat_id: "oc_z" } }], blocked: false,
    });
    const changed = scopeFromSelection(new Map([["oc_z", "Z"], ["oc_A", "A"], ["oc_0", "Zero"]]));
    expect(scopeChanges({ a: { scope: changed, confirmed: false } }, p)).toEqual({ changes: [], blocked: true });
    expect(scopeChanges({ a: { scope: changed, confirmed: true } }, p)).toEqual({ changes: [{ profile: "a", scope: { mode: "private_and_groups", chat_ids: ["oc_0", "oc_A", "oc_z"] }, confirm_group: true }], blocked: false });
    for (const chat_ids of [["oc_1"], ["oc_1", "oc_1"], ["oc_1", "x"], Array.from({ length: 201 }, (_, i) => `oc_${i}`)]) {
      expect(scopeChanges({ a: { scope: { mode: "private_and_groups", chat_ids }, confirmed: true } }, p)).toEqual({ changes: [], blocked: true });
    }
  });
  it("never converts malformed readback or an overlong/repeated page into completion", () => {
    const row = { chat_id: "oc_A", name: "A" };
    for (const invalid of [null, {}, { groups: [null] }, { groups: [row, row] }, { groups: [row], next_page_token: "" }, { groups: [row], next_page_token: 1 }, { groups: Array.from({ length: 21 }, (_, i) => ({ chat_id: `oc_${i}`, name: "A" })) }]) {
      expect(readFeishuGroupPage(invalid)).toBeNull();
    }
    expect(readFeishuGroupPage({ groups: [row], next_page_token: "opaque==" })).toEqual({ groups: [row], next_page_token: "opaque==" });
    expect(readFeishuGroupPage({ groups: [] })).toEqual({ groups: [], next_page_token: null });
  });
  it("enables All only for a complete, nonempty cohort, counting saved-but-unlisted groups against capacity", () => {
    const cohort = new Map([["oc_A", "A"], ["oc_B", "B"]]);
    const selected = new Map([["oc_A", "A"], ["oc_Z", "Missing"]]);
    expect(groupSelectionState(selected, cohort, false)).toEqual({ all: false, mixed: true, canToggle: false, wouldSelect: 3 });
    expect(groupSelectionState(selected, cohort, true)).toEqual({ all: false, mixed: true, canToggle: true, wouldSelect: 3 });
    expect(groupSelectionState(new Map([...selected, ...cohort]), cohort, true)).toEqual({ all: true, mixed: false, canToggle: true, wouldSelect: 3 });
    expect(groupSelectionState(new Map(), new Map(), true).canToggle).toBe(false);
    const full = new Map(Array.from({ length: 200 }, (_, i) => [`oc_${i}`, "Group"]));
    expect(groupSelectionState(selected, full, true)).toEqual({ all: false, mixed: true, canToggle: false, wouldSelect: 202 });
  });
  it("maps the stable group-flow codes to their recovery copy", () => {
    for (const code of ["feishu_profile_not_authenticated", "feishu_profile_mismatch", "feishu_cli_unavailable", "feishu_group_list_unavailable", "feishu_bot_not_in_group", "feishu_group_invalid"]) expect(isGroupListFailure(code)).toBe(true);
    expect(isGroupListFailure("feishu_gateway_limit")).toBe(false);
    expect(groupListMessageKey("feishu_bot_not_in_group")).toBe("externalAccess.feishuGroupBotNotInGroup");
    expect(groupListMessageKey("network")).toBe("externalAccess.feishuGroupListFailed");
    expect(groupSaveMessageKey("feishu_group_confirm_required")).toBe("externalAccess.feishuGroupConfirmRequired");
    expect(groupSaveMessageKey("feishu_bindings_invalid")).toBeNull();
    expect(groupSaveMessageKey("feishu_group_list_unavailable")).toBe("externalAccess.feishuGroupListUnavailable");
    expect(groupSaveMessageKey("external_access_busy")).toBe("externalAccess.feishuGroupBusy");
    expect(groupSaveMessageKey("feishu_group_limit")).toBe("externalAccess.feishuGroupLimit");
    expect(groupSaveMessageKey("feishu_bindings_limit")).toBe("externalAccess.feishuGroupSettingsLimit");
    for (const key of ["externalAccess.feishuScopePrivate", "externalAccess.feishuGroupsConfirm", "externalAccess.feishuGroupsRisk"]) {
      expect(() => t(key as never)).not.toThrow();
    }
  });
});


describe("explicit Feishu save and connect", () => {
  const host = projection({ ...bound("team-a", "team-b"), mem_epoch: 5, feishu_multi_group_supported: true, feishu_save_and_connect_supported: true,
    profiles: [...profiles, { name: "new", app_id: "cli_new", ready: true }] });
  const draft = { general_enabled: true, feishu_profiles: ["team-a", "new"] };
  const scope = { mode: "private_and_group" as const, chat_id: "oc_group", group_name: "Display only" };
  it("pins the saved identity for a changed offline binding and never submits other edits", () => {
    const edit = { profile: "team-a", scope, confirmed: true };
    expect(planAccessSave(host, draft, { ...edit, confirmed: false })).toBeUndefined();
    expect(planAccessSave(host, draft, { ...edit, profile: "team-b" })).toBeUndefined();
    expect(planAccessSave(host, draft, edit)?.payload).toEqual({
      ...draftFrom(host), mem_epoch: 5, save_and_connect: true, expected_app_ids: { "team-a": "cli_team-a" },
      previous: { ...draftFrom(host), feishu_scopes: ["team-a", "team-b"].map(profile => ({ profile, scope: { mode: "private_only" } })) },
      feishu_scopes: [{ profile: "team-a", scope: { mode: "private_and_group", chat_id: "oc_group" }, confirm_group: true }],
    });
    expect(planAccessSave({ ...host, feishu_bindings: [{ profile: "team-a", running: false }] }, draft, edit)).toBeUndefined();
  });
  it("adds a selected new bot with its displayed ID in one operation", () => {
    const plan = planAccessSave(host, draft, { profile: "new", scope, confirmed: true })!;
    expect(plan.targets).toEqual(["new"]);
    expect(plan.payload).toMatchObject({ general_enabled: null, feishu_profiles: ["team-a", "team-b", "new"], expected_app_ids: { new: "cli_new" }, save_and_connect: true });
    expect(planAccessSave(host, draft, "feishu")?.payload).toEqual({ ...draft, general_enabled: null, previous: draftFrom(host), mem_epoch: 5, save_and_connect: true, expected_app_ids: { new: "cli_new" } });
  });
  it("never opts in on General, removal, unchanged scopes or old Hosts", () => {
    expect(planAccessSave(host, draft, "general")?.payload).toEqual({ ...draftFrom(host), general_enabled: true, previous: draftFrom(host), mem_epoch: 5 });
    expect(planAccessSave(host, { ...draft, feishu_profiles: ["team-a"] }, "feishu")?.payload).not.toHaveProperty("save_and_connect");
    expect(planAccessSave(host, draft, { profile: "team-a", scope: { mode: "private_only" }, confirmed: false })).toBeUndefined();
    const old = planAccessSave({ ...host, feishu_save_and_connect_supported: undefined }, draft, { profile: "team-a", scope, confirmed: true })!;
    expect(old.payload).not.toHaveProperty("save_and_connect");
    expect(old.payload).not.toHaveProperty("expected_app_ids");
  });
  it("rebases only unsent changes, not stale sibling settings", () => {
    expect(rebaseAccessDraft(draftFrom(host), draft, { general_enabled: false, feishu_profiles: ["team-b", "other"] })).toEqual({ general_enabled: true, feishu_profiles: ["other", "new"] });
  });
});
