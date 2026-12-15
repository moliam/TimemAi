import { describe, expect, it } from "vitest";
import { localFileTarget, previewLineFragment } from "../src/file_links";

const cwd = "/home/alice/project";

describe("localFileTarget", () => {
  it("recognizes explicit file URLs and decodes paths", () => {
    expect(localFileTarget("file:///home/alice/project/a.md", cwd)).toBe(
      "/home/alice/project/a.md",
    );
    expect(localFileTarget("file:///home/alice/project/a%20b.md", cwd)).toBe(
      "/home/alice/project/a b.md",
    );
    expect(localFileTarget("file:///C:/Users/alice/a.md", cwd)).toBe(
      "C:/Users/alice/a.md",
    );
    expect(localFileTarget("C:\\Users\\alice\\a.md", cwd)).toBe(
      "C:/Users/alice/a.md",
    );
    expect(localFileTarget("/home/alice/project/a%20b.md#L2", cwd)).toBe(
      "/home/alice/project/a b.md",
    );
    expect(localFileTarget("file://server/share/a.md", cwd)).toBeUndefined();
  });

  it("recognizes absolute workspace paths and likely files outside it", () => {
    expect(localFileTarget("/home/alice/project/README", cwd)).toBe(
      "/home/alice/project/README",
    );
    expect(localFileTarget("/home/alice/project/sub/a.md", cwd)).toBe(
      "/home/alice/project/sub/a.md",
    );
    expect(localFileTarget("/tmp/screenshot.png", cwd)).toBe(
      "/tmp/screenshot.png",
    );
    expect(localFileTarget("/home/alice/project", cwd)).toBe(
      "/home/alice/project",
    );
  });

  it("leaves app routes, external URLs and anchors alone", () => {
    expect(localFileTarget("/docs", cwd)).toBeUndefined();
    expect(localFileTarget("/settings/general", cwd)).toBeUndefined();
    expect(localFileTarget("https://example.com/a.md", cwd)).toBeUndefined();
    expect(localFileTarget("mailto:a@example.com", cwd)).toBeUndefined();
    expect(localFileTarget("#section", cwd)).toBeUndefined();
    expect(localFileTarget("//example.com/a.md", cwd)).toBeUndefined();
  });

  it("supports relative workspace paths and hidden files", () => {
    expect(localFileTarget("./src/main.ts", cwd)).toBe("./src/main.ts");
    expect(localFileTarget("../shared/a.md", cwd)).toBe("../shared/a.md");
    expect(localFileTarget("src/main.ts", cwd)).toBe("src/main.ts");
    expect(localFileTarget("src/a%20b.ts#L4", cwd)).toBe("src/a b.ts");
    expect(localFileTarget(".env", cwd)).toBe(".env");
    expect(localFileTarget("README", cwd)).toBeUndefined();
  });
});

describe("previewLineFragment", () => {
  it("keeps a single-line L anchor and ignores other fragments", () => {
    expect(previewLineFragment("src/a.cc#L150")).toBe("#L150");
    expect(previewLineFragment("src/a.cc#l12")).toBe("#L12");
    expect(previewLineFragment("src/a.cc")).toBe("");
    expect(previewLineFragment("src/a.cc#L10-L20")).toBe("");
    expect(previewLineFragment(undefined)).toBe("");
    expect(previewLineFragment("a.cc#L0")).toBe("");
    expect(previewLineFragment("a.cc#L12#other")).toBe("");
    expect(previewLineFragment("a.cc?name=:150")).toBe("");
    expect(previewLineFragment("a.cc#L99999999999")).toBe("");
  });

  it("recognizes extensionless build files and line anchors without taking over routes or schemes", () => {
    expect(localFileTarget("Dockerfile", cwd)).toBe("Dockerfile");
    expect(localFileTarget("Dockerfile#L150", cwd)).toBe("Dockerfile");
    expect(localFileTarget("Makefile:42", cwd)).toBe("Makefile");
    expect(localFileTarget("run#L2", cwd)).toBe("run");
    expect(localFileTarget("run#section", cwd)).toBeUndefined();
    expect(localFileTarget("/docs#L2", cwd)).toBeUndefined();
    expect(localFileTarget("tel:123", cwd)).toBeUndefined();
    expect(localFileTarget("tel:123#L4", cwd)).toBeUndefined();
    expect(localFileTarget("javascript:123", cwd)).toBeUndefined();
    expect(localFileTarget("sample%3A150.ts", cwd)).toBe("sample:150.ts");
  });

  it("separates the file from source locations on all supported platforms", () => {
    for (const [link, path] of [
      ["a.cc:150", "a.cc"],
      ["src/a.cc:150:8", "src/a.cc"],
      ["/work/source%20file.cc#L150", "/work/source file.cc"],
      ["C:\\work\\a.cc#L150", "C:/work/a.cc"],
      ["file:///C:/work/a.cc:150", "C:/work/a.cc"],
      ["file:///src/a.cc#L150", "/src/a.cc"],
    ] as const) {
      expect(localFileTarget(link, cwd)).toBe(path);
      expect(previewLineFragment(link)).toBe("#L150");
    }
    expect(localFileTarget("src/a%3A150", cwd)).toBe("src/a:150");
    expect(previewLineFragment("src/a%3A150")).toBe("");
    expect(localFileTarget("https://example.com:443")).toBeUndefined();
  });
});
