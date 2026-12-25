import { describe, expect, it } from "vitest";
import { getLocale, setLocale, t } from "../src/i18n";
import { zh, type Strings } from "../src/i18n/strings.zh";
import { en } from "../src/i18n/strings.en";

function keysOf(catalog: Strings): string[] {
  return Object.entries(catalog).flatMap(([domain, entries]) =>
    Object.keys(entries).map((name) => `${domain}.${name}`),
  );
}

describe("i18n catalogs", () => {
  it("keep zh and en key sets identical", () => {
    expect(keysOf(en).sort()).toEqual(keysOf(zh).sort());
  });

  it("hold non-empty string values in both languages", () => {
    for (const catalog of [zh, en]) {
      for (const entries of Object.values(catalog)) {
        for (const value of Object.values(entries)) {
          expect(typeof value).toBe("string");
          expect(value.length).toBeGreaterThan(0);
        }
      }
    }
  });

  it("interpolate named params without touching unknown ones", () => {
    setLocale("zh");
    expect(t("sessions.selectForDelete", { name: "A/B" })).toBe("选择删除 A/B");
    expect(t("composer.charCount", { count: 12 })).toBe("12 字符");
    expect(t("composer.charCount")).toContain("{count}");
  });

  it("switch languages at runtime and fall back to the key for unknown entries", () => {
    setLocale("zh");
    expect(t("common.cancel")).toBe("取消");
    setLocale("en");
    expect(getLocale()).toBe("en");
    expect(t("common.cancel")).toBe("Cancel");
    expect(t("nope.missing" as never)).toBe("nope.missing");
    setLocale("zh");
    expect(t("common.cancel")).toBe("取消");
  });

  it("uses one concise conversation-compression status line", () => {
    setLocale("zh");
    expect(t("context.compressing")).toBe("对话压缩中...");
    expect(t("context.compressing")).not.toContain("上下文");
    setLocale("en");
    expect(t("context.compressing")).toBe("Conversation compressing...");
    setLocale("zh");
  });

  it("calls product Sessions Agents in localized UI copy", () => {
    for (const catalog of [zh, en]) {
      const legacyLabels = Object.entries(catalog).flatMap(([domain, entries]) =>
        Object.entries(entries).filter(([name, value]) => {
          // This diagnostic refers to the OS login session, not a Timem Agent.
          if (domain === "system" && name === "resourceMemSharedRootHint") return false;
          return /会话|\bsessions?\b/i.test(value);
        }).map(([name]) => `${domain}.${name}`),
      );
      expect(legacyLabels).toEqual([]);
    }
    expect(zh.sessions.copyId).toBe("复制 Agent ID");
    expect(en.sessions.copyId).toBe("Copy Agent ID");
  });

  it("names the mailbox as Cross-Agent info and labels the Agent ID", () => {
    setLocale("zh");
    expect(t("mailbox.title")).toBe("跨 Agent 信息");
    expect(t("mailbox.sessionIdLabel")).toBe("本 Agent ID");
    expect(t("mailbox.copyAddress")).toBe("复制 Agent ID");
    expect(t("mailbox.headerHint")).toBe(
      "在 AI 提示词中提供 Agent ID，即可与其他 Agent 协作。",
    );
    setLocale("en");
    expect(t("mailbox.title")).toBe("Cross-Agent info");
    expect(t("mailbox.sessionIdLabel")).toBe("This Agent’s ID");
    setLocale("zh");
  });

  it("use a deterministic default locale in non-browser tests", () => {
    expect(["zh", "en"]).toContain(getLocale());
  });
});
