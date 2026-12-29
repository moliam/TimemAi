import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { setLocale } from "../src/i18n";
import { armedReviewAfterReply, InactiveRow, shareAction, ShareTargets, SkillHeaderRefresh } from "../src/skill_panel";
import type { SkillInactive } from "../src/protocol";

const detail = (status: SkillInactive["status"], provenance: SkillInactive["provenance"] = "proven"): SkillInactive =>
  ({ name: "demo", root: "/r", path: "/r/demo/SKILL.md", status, provenance });

describe("inactive skill rows", () => {
  it("a proven changed row reloads the same Skill in one click and never previews", () => {
    setLocale("zh");
    const request = vi.fn();
    const html = renderToStaticMarkup(<InactiveRow name="demo" detail={detail({ kind: "changed", current_id: "cur" })} request={request} busy={false} />);
    expect(html).toContain('data-skill-provenance="proven"');
    expect(html).toContain("已修改，未加载：demo");
    expect(html).toContain("重新加载");
    expect(html).not.toContain("预览当前版本");
    expect(html).not.toContain("无法证明是同一来源");
  });

  it("an unproven changed row (legacy or retargeted) offers review, never the reload shortcut", () => {
    setLocale("en");
    const request = vi.fn();
    const html = renderToStaticMarkup(<InactiveRow name="demo" detail={detail({ kind: "changed", current_id: "cur" }, "unproven")} request={request} busy={false} />);
    expect(html).toContain('data-skill-provenance="unproven"');
    expect(html).toContain("the same source cannot be proven");
    expect(html).toContain("Preview current version");
    expect(html).not.toContain(">Reload<");
  });

  it("an unproven row's review hands its exact current id to the content request itself, never to separate state", () => {
    setLocale("en");
    const request = vi.fn();
    const html = renderToStaticMarkup(<InactiveRow name="demo" detail={detail({ kind: "changed", current_id: "cur-exact" }, "unproven")} request={request} busy={false} />);
    expect(html).not.toContain("setReviewId");
    // The row's contract: a review is one request that carries its own intent.
    expect(request).not.toHaveBeenCalled();
    const panel = readFileSync(new URL("../src/skill_panel.tsx", import.meta.url), "utf8");
    const review = panel.match(/request\(\{ op: "content", id: status\.current_id \}, status\.current_id\)/);
    expect(review).not.toBeNull();
    expect(panel).not.toMatch(/setReviewId\(status\.current_id\)/);
  });

  it("only the matching successful reply of the review's own content request arms enable-this-version", () => {
    const id = "cur-exact";
    // click review -> the request carries the intent -> its own current reply arms the exact id
    expect(armedReviewAfterReply({ kind: "result", op: "content", review: id })).toBe(id);
    // a plain preview from the catalog (no intent) authorises nothing
    expect(armedReviewAfterReply({ kind: "result", op: "content" })).toBeUndefined();
    expect(armedReviewAfterReply("plain")).toBeUndefined();
    // the catalog went stale before the reply (skills_changed arrived): nothing armed
    expect(armedReviewAfterReply("stale")).toBeUndefined();
    // rejected or timed out content request: nothing armed
    expect(armedReviewAfterReply({ kind: "rejected", op: "content", review: id })).toBeUndefined();
    expect(armedReviewAfterReply("timeout")).toBeUndefined();
    // a reply of another op (targets/scan) never carries a review
    expect(armedReviewAfterReply({ kind: "result", op: "targets", review: id })).toBeUndefined();
    expect(armedReviewAfterReply({ kind: "result", op: "scan", review: id })).toBeUndefined();
  });

  it("a malformed file is searchable and says to fix and rescan; it has no reload", () => {
    setLocale("zh");
    const request = vi.fn();
    const html = renderToStaticMarkup(<InactiveRow name="demo" detail={detail({ kind: "invalid" }, "unproven")} request={request} busy={false} setReviewId={vi.fn()} />);
    expect(html).toContain('data-skill-state="invalid"');
    expect(html).toContain("SKILL.md 格式有误，未加载：demo");
    expect(html).toContain("重新扫描");
    expect(html).not.toContain("重新加载");
    expect(html).not.toContain("预览当前版本");
  });

  it("an older Host without typed details keeps the legacy row and forget", () => {
    setLocale("zh");
    const html = renderToStaticMarkup(<InactiveRow name="demo" request={vi.fn()} busy={false} />);
    expect(html).toContain("内容或路径已变化，未加载：demo");
    expect(html).toContain("移除选择");
    expect(html).not.toContain("重新加载");
    expect(html).not.toContain("data-skill-state");
  });

  it("the panel header refresh is the one deliberate recovery control on a capable Host, and an exact scan on an old one", () => {
    setLocale("zh");
    const capableHtml = renderToStaticMarkup(<SkillHeaderRefresh supportsRefresh request={vi.fn()} busy={false} />);
    // Accessible label and tooltip name the recovery.
    expect(capableHtml).toContain('aria-label="刷新"');
    expect(capableHtml).toContain('title="重新校验已启用的 Skill：文件恢复或修复后会重新可用；普通扫描不会改动设置。"');
    // The header is the only deliberate recovery control: the panel source
    // binds the `refresh` mutation to exactly this control, never the list.
    const panel = readFileSync(new URL("../src/skill_panel.tsx", import.meta.url), "utf8");
    const refreshBinds = panel.match(/op: "refresh"/g)?.length ?? 0;
    expect(refreshBinds).toBe(1);
    const oldHtml = renderToStaticMarkup(<SkillHeaderRefresh supportsRefresh={false} request={vi.fn()} busy={false} />);
    expect(oldHtml).toContain('aria-label="重新扫描"');
    expect(oldHtml).toContain('title="重新扫描"');
    expect(oldHtml).not.toContain('aria-label="刷新"');
  });

  it("a refreshed reply keeps its recovered names as history but applies its catalog only while nothing newer invalidated it", () => {
    // Supported two-tab ordering: both change broadcasts were delivered before
    // the earlier private result, so that catalog is obsolete and must not be
    // applied; the recovered names (the mutation's outcome) are still kept,
    // and the matching follow-up Scan supplies catalog/count.
    const panel = readFileSync(new URL("../src/skill_panel.tsx", import.meta.url), "utf8");
    const branch = panel.slice(panel.indexOf('case "refreshed":'), panel.indexOf('case "changed":'));
    const keep = branch.indexOf("setRecovered(result.recovered);");
    const guard = branch.indexOf("if (stale.current) break;");
    const apply = branch.indexOf("setCatalog({ ...result.catalog, enabledNames });");
    expect(keep).toBeGreaterThan(-1);
    expect(guard).toBeGreaterThan(keep);
    expect(apply).toBeGreaterThan(guard);
    // The same shape as the ordinary catalog branch: stale replies never apply.
    const catalogBranch = panel.slice(panel.indexOf('case "catalog":'), panel.indexOf('case "content":'));
    expect(catalogBranch).toContain("if (!stale.current)");
    // The invalidation path really issues the follow-up read after the reply.
    expect(panel).toMatch(/if \(stale\.current\) refresh\(\);/);
    // No protocol/generation counters were introduced.
    expect(panel).not.toMatch(/generation|seqno|revision:/);
  });

  it("the share opt-in is sent only when the Host advertises it and the user ticked it", () => {
    expect(shareAction({ kind: "one", session_id: "s2" }, true, false)).toEqual({ op: "share", target_session_id: "s2" });
    expect(shareAction({ kind: "one", session_id: "s2" }, false, true)).toEqual({ op: "share", target_session_id: "s2" });
    expect(shareAction({ kind: "one", session_id: "s2" }, true, true)).toEqual({ op: "share", target_session_id: "s2", repair_stale: true });
    expect(shareAction({ kind: "group" }, true, false)).toEqual({ op: "share_group" });
    expect(shareAction({ kind: "group" }, true, true)).toEqual({ op: "share_group", repair_stale: true });
  });
});

describe("skill share repair option", () => {
  const page = { kind: "targets", offset: 0, total: 1, targets: [{ session_id: "id_a", display_name: "A", question: "" }] } as const;
  const render = (locale: "zh" | "en", supportsRepair = true) => {
    setLocale(locale);
    return renderToStaticMarkup(<ShareTargets page={page as never} request={() => {}} busy={false} supportsRepair={supportsRepair} />);
  };

  it("names the narrowed behaviour and ties the native checkbox to its explanation", () => {
    const zh = render("zh");
    expect(zh).toContain("同时修复符合条件的同名 Skill");
    expect(zh).toContain("可以更新同一来源的旧版本。原文件的来源能确认但格式有误时，也可以换成对方已能访问的版本。当前版本仍可用、已关闭、找不到文件、无法访问或无法确认来源的 Skill 不会被替换。");
    // The lead explanation qualifies "keeps settings" as the default so it no longer contradicts the opt-in below.
    expect(zh).toContain("分享目录和开关设置，不复制文件。默认保留接收方已有的同名 Skill 设置。");
    expect(zh).not.toContain("同名 Skill 保留目标 Agent 的设置。");
    const en = render("en");
    expect(en).toContain("Also repair eligible Skills with the same name");
    expect(en).toContain("This can update an older version from the same source. If the original file can be verified but is malformed, it can switch to a version the recipient can already access. Skills already using a current version, disabled Skills, and selections with missing, inaccessible, or unverified files are left unchanged.");
    expect(en).toContain("Share folders and on/off settings without copying files. By default, the recipient keeps their existing settings for Skills with the same name.");
    expect(en).not.toContain("The other Agent keeps its existing settings.");
    for (const html of [zh, en]) {
      const checkbox = html.match(/<input[^>]*type="checkbox"[^>]*>/)?.[0] ?? "";
      const described = checkbox.match(/aria-describedby="([^"]+)"/)?.[1];
      expect(described).toBeTruthy();
      expect(html).toContain(`<p class="skill-explain" id="${described}">`);
      expect(checkbox).not.toMatch(/checked/);
    }
  });

  it("keeps the option and its explanation off hosts without repair support", () => {
    expect(render("zh", false)).not.toContain("skill-repair");
    expect(render("zh", false)).not.toContain("skill-explain\" id=");
  });

  it("sends the repair flag only when the option is checked", () => {
    expect(shareAction({ kind: "one", session_id: "id_a" }, false, true)).not.toHaveProperty("repair_stale");
    expect(shareAction({ kind: "one", session_id: "id_a" }, true, true)).toMatchObject({ op: "share", target_session_id: "id_a", repair_stale: true });
    expect(shareAction({ kind: "group" }, true, true)).toMatchObject({ op: "share_group", repair_stale: true });
    expect(shareAction({ kind: "group" }, true, false)).not.toHaveProperty("repair_stale");
  });
});
