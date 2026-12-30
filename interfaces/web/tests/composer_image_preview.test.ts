import { describe, expect, it } from "vitest";
import {
  PREVIEW_IMAGE_MAX_BYTES,
  PREVIEW_IMAGE_MAX_FILES,
  admitPendingPreviewFiles,
  admitPastedImageFile,
  isPreviewableImageFile,
  keepPastedImageFiles,
  stagePendingPreviewFile,
} from "../src/composer_image_preview";
import type { Attachment } from "../src/protocol";

const png = (size = 10) => new File([new Uint8Array(size)], "shot.png", { type: "image/png" });
const attachment = (id: string): Attachment => ({ id, name: `${id}.png`, path: `/tmp/${id}`, bytes: 10 });

describe("isPreviewableImageFile", () => {
  it("accepts raster images under the byte cap", () => {
    for (const type of ["image/png", "image/jpeg", "image/webp", "image/gif", "IMAGE/PNG"]) {
      expect(isPreviewableImageFile(new File([new Uint8Array(4)], "x", { type }))).toBe(true);
    }
    expect(isPreviewableImageFile(png(PREVIEW_IMAGE_MAX_BYTES))).toBe(true);
  });
  it("rejects documents, octet streams, empty and oversized files", () => {
    for (const type of ["image/svg+xml", "text/html", "application/octet-stream", "image/avif", ""]) {
      expect(isPreviewableImageFile(new File([new Uint8Array(4)], "x", { type }))).toBe(false);
    }
    expect(isPreviewableImageFile(png(0))).toBe(false);
    expect(isPreviewableImageFile(png(PREVIEW_IMAGE_MAX_BYTES + 1))).toBe(false);
  });
});

describe("keepPastedImageFiles", () => {
  it("releases Files whose attachment left the draft and keeps the rest", () => {
    const kept = new Map([["a", png()], ["b", png()]]);
    const next = keepPastedImageFiles(kept, [attachment("b")]);
    expect(next?.keys().toArray()).toEqual(["b"]);
    expect(kept.size).toBe(2);
  });
  it("returns null when nothing changed", () => {
    const kept = new Map([["a", png()]]);
    expect(keepPastedImageFiles(kept, [attachment("a"), attachment("z")])).toBeNull();
  });
});

describe("admitPastedImageFile", () => {
  it("ignores non-image and missing Files", () => {
    const kept = new Map<string, File>();
    expect(admitPastedImageFile(kept, "a", undefined)).toBeNull();
    expect(admitPastedImageFile(kept, "a", new File([new Uint8Array(1)], "x.svg", { type: "image/svg+xml" }))).toBeNull();
    expect(kept.size).toBe(0);
  });
  it("is bounded to the newest MAX_FILES and replaces a re-uploaded id", () => {
    let kept = new Map<string, File>();
    for (let i = 0; i < PREVIEW_IMAGE_MAX_FILES + 2; i++) {
      kept = admitPastedImageFile(kept, `id${i}`, png())!;
    }
    expect(kept.size).toBe(PREVIEW_IMAGE_MAX_FILES);
    expect(kept.has("id0")).toBe(false);
    expect(kept.has("id1")).toBe(false);
    expect(kept.has(`id${PREVIEW_IMAGE_MAX_FILES + 1}`)).toBe(true);
    const newest = png(20);
    const replaced = admitPastedImageFile(kept, `id${PREVIEW_IMAGE_MAX_FILES + 1}`, newest)!;
    expect(replaced.get(`id${PREVIEW_IMAGE_MAX_FILES + 1}`)?.size).toBe(20);
    expect(replaced.keys().toArray().at(-1)).toBe(`id${PREVIEW_IMAGE_MAX_FILES + 1}`);
  });
});

describe("admitPendingPreviewFiles (Host list is the authority)", () => {
  const run = (pending: Map<string, File>, attachments: Attachment[], kept: Record<string, Map<string, File>> = {}) => {
    let state = kept;
    admitPendingPreviewFiles({ generation: 1, pending }, attachments, (update) => { state = update(state); }, "s1");
    return state;
  };
  it("admits a finished upload only once the Host lists its id, and keeps it pending before", () => {
    const pending = new Map([["a", png()]]);
    let state = run(pending, [], {});
    expect(state).toEqual({});
    expect(pending.size).toBe(1);
    state = run(pending, [attachment("a")], state);
    expect(state.s1?.get("a")?.size).toBe(10);
    expect(pending.size).toBe(0);
  });
  it("never previews an id the Host did not list (removed before the response)", () => {
    const pending = new Map([["a", png()]]);
    const state = run(pending, [attachment("other")]);
    expect(state).toEqual({});
    expect(pending.size).toBe(1);
    const later = run(pending, [attachment("other")], state);
    expect(later).toEqual({});
  });
  it("is bounded by the per-draft cap when admitting", () => {
    const pending = new Map<string, File>();
    const attachments: Attachment[] = [];
    for (let i = 0; i < PREVIEW_IMAGE_MAX_FILES + 1; i++) { pending.set(`id${i}`, png()); attachments.push(attachment(`id${i}`)); }
    const state = run(pending, attachments);
    expect(state.s1?.size).toBe(PREVIEW_IMAGE_MAX_FILES);
    expect(state.s1?.has("id0")).toBe(false);
    expect(pending.size).toBe(0);
  });
});

describe("stagePendingPreviewFile (pending is hard-capped)", () => {
  // Finished responses are not bounded by the one-concurrent-upload gate: each
  // `finally` releases it while the Host projection may never come.
  const finishedUploadsNeverListed = (count: number) => {
    const draft = { generation: 1, pending: null as Map<string, File> | null };
    const evicted: string[] = [];
    for (let i = 0; i < count; i++) evicted.push(...stagePendingPreviewFile(draft, `id${i}`, png()));
    return { draft, evicted };
  };
  it("never holds more than PREVIEW_IMAGE_MAX_FILES never-listed Files, FIFO", () => {
    const { draft, evicted } = finishedUploadsNeverListed(PREVIEW_IMAGE_MAX_FILES + 10);
    expect(draft.pending?.size).toBe(PREVIEW_IMAGE_MAX_FILES);
    expect(evicted).toEqual(Array.from({ length: 10 }, (_, i) => `id${i}`));
    // the 16 newest survive: id10 .. id25
    expect(draft.pending?.has(`id${PREVIEW_IMAGE_MAX_FILES + 9}`)).toBe(true);
    expect(draft.pending?.has("id9")).toBe(false);
    expect(draft.pending?.has("id10")).toBe(true);
    // still capped after more responses: the next oldest (id10) leaves
    stagePendingPreviewFile(draft, "late", png());
    expect(draft.pending?.size).toBe(PREVIEW_IMAGE_MAX_FILES);
    expect(draft.pending?.has("id10")).toBe(false);
    expect(draft.pending?.has("late")).toBe(true);
  });
  it("an evicted never-listed id never previews, later listed ids still do", () => {
    const { draft } = finishedUploadsNeverListed(PREVIEW_IMAGE_MAX_FILES + 1);
    let state: Record<string, Map<string, File>> = {};
    const attachments = [attachment("id0"), attachment(`id${PREVIEW_IMAGE_MAX_FILES}`)];
    admitPendingPreviewFiles(draft, attachments, (update) => { state = update(state); }, "s1");
    expect(state.s1?.has("id0")).toBe(false);
    expect(state.s1?.has(`id${PREVIEW_IMAGE_MAX_FILES}`)).toBe(true);
    expect(draft.pending?.size).toBe(PREVIEW_IMAGE_MAX_FILES - 1);
  });
  it("re-staging the same id replaces it without growing", () => {
    const draft = { generation: 1, pending: null as Map<string, File> | null };
    stagePendingPreviewFile(draft, "a", png());
    stagePendingPreviewFile(draft, "a", png(20));
    expect(draft.pending?.size).toBe(1);
    expect(draft.pending?.get("a")?.size).toBe(20);
  });
});
