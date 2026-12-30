// Preview of an image the user attached to the composer draft, from the local
// File that was pasted or picked before upload. Ephemeral UI state only: the
// bytes never leave the browser again, are not persisted, and are dropped as
// soon as the attachment leaves the draft (see `keepPastedImageFiles`).
import type { Attachment } from "./protocol";

/** Raster formats the browser decodes to pixels and the Host accepts as
 * images. SVG and HTML are excluded: they are documents, not pixels. */
const PREVIEW_IMAGE_TYPES: ReadonlySet<string> = new Set([
  "image/png",
  "image/jpeg",
  "image/webp",
  "image/gif",
]);

/** Below the Host's upload cap; a larger File is never read for preview. */
export const PREVIEW_IMAGE_MAX_BYTES = 16 * 1024 * 1024;
/** Decoded-pixel ceiling (the browser decodes the whole image at once). */
export const PREVIEW_IMAGE_MAX_PIXELS = 24_000_000;
/** Files kept per composer draft; a pasted batch beyond this keeps the newest. */
export const PREVIEW_IMAGE_MAX_FILES = 16;

export function isPreviewableImageFile(file: Pick<File, "type" | "size">): boolean {
  return PREVIEW_IMAGE_TYPES.has(file.type.toLowerCase()) && file.size > 0 && file.size <= PREVIEW_IMAGE_MAX_BYTES;
}

/** Decode a kept File to a data URL for the preview, or a reason it cannot be
 * shown. Bounded by type, bytes and decoded pixels; nothing is written. */
export async function decodePreviewImage(
  file: File,
): Promise<{ ok: true; src: string; width: number; height: number } | { ok: false; reason: "unsupported" | "too_large" | "decode_failed" | "too_many_pixels" }> {
  if (!isPreviewableImageFile(file)) return { ok: false, reason: file.size > PREVIEW_IMAGE_MAX_BYTES ? "too_large" : "unsupported" };
  const src = await new Promise<string | null>((resolve) => {
    const reader = new FileReader();
    reader.onerror = () => resolve(null);
    reader.onload = () => (typeof reader.result === "string" ? resolve(reader.result) : resolve(null));
    reader.readAsDataURL(file);
  });
  if (src === null) return { ok: false, reason: "decode_failed" };
  const size = await new Promise<{ width: number; height: number } | null>((resolve) => {
    const image = new Image();
    image.onload = () => resolve({ width: image.naturalWidth, height: image.naturalHeight });
    image.onerror = () => resolve(null);
    image.src = src;
  });
  if (!size) return { ok: false, reason: "decode_failed" };
  if (size.width * size.height > PREVIEW_IMAGE_MAX_PIXELS) return { ok: false, reason: "too_many_pixels" };
  return { ok: true, src, width: size.width, height: size.height };
}

/** Keep only Files whose attachment is still part of the draft. Sent,
 * removed, queued-away or otherwise gone attachments release their bytes. */
export function keepPastedImageFiles(
  kept: ReadonlyMap<string, File>,
  attachments: readonly Attachment[],
): Map<string, File> | null {
  let next: Map<string, File> | null = null;
  for (const id of kept.keys()) {
    if (attachments.some((attachment) => attachment.id === id)) continue;
    next ??= new Map(kept);
    next.delete(id);
  }
  return next;
}

/** Draft-scoped preview bookkeeping shared by the upload response and the
 * Host attachment projection. `pending` holds Files of finished uploads whose
 * attachment id the Host has not listed yet; it is hard-capped (see
 * `stagePendingPreviewFile`) and cleared on every Agent switch. */
export type PreviewDraft = { generation: number; pending: Map<string, File> | null };

/** Stage a finished upload's File for its attachment id until the Host lists
 * it. Completed responses are NOT bounded by the one-concurrent-upload gate
 * (each `finally` releases that gate while the projection may never come), so
 * `pending` is capped here by the same per-draft limit as the kept map, FIFO:
 * the oldest not-yet-listed id is dropped first. A dropped id simply never
 * previews (exactly like a never-listed id); the upload and the Host's
 * attachment data are untouched. Returns the ids evicted. */
export function stagePendingPreviewFile(draft: PreviewDraft, attachmentId: string, file: File): string[] {
  const pending = (draft.pending ??= new Map());
  const evicted: string[] = [];
  pending.delete(attachmentId);
  pending.set(attachmentId, file);
  while (pending.size > PREVIEW_IMAGE_MAX_FILES) {
    const oldest = pending.keys().next().value;
    if (oldest === undefined) break;
    pending.delete(oldest);
    evicted.push(oldest);
  }
  return evicted;
}

/** Move a finished upload's File into the kept map only once the Host lists
 * its attachment id (the list is the authority). An id the Host never lists
 * (removed before `file_uploaded`, or a response for a draft the user left)
 * stays pending and never previews until it is evicted by the cap or the
 * Agent switch clears the draft. */
export function admitPendingPreviewFiles(
  draft: PreviewDraft,
  attachments: readonly Attachment[],
  setKept: (update: (current: Record<string, Map<string, File>>) => Record<string, Map<string, File>>) => void,
  activeSessionId: string,
): void {
  const pending = draft.pending;
  if (!pending || pending.size === 0) return;
  const listed = new Map<string, File>();
  for (const [id, file] of pending) {
    if (attachments.some((attachment) => attachment.id === id)) {
      listed.set(id, file);
      pending.delete(id);
    }
  }
  if (listed.size === 0) return;
  setKept((current) => {
    let next = current[activeSessionId] ?? new Map<string, File>();
    let changed = false;
    for (const [id, file] of listed) {
      const admitted = admitPastedImageFile(next, id, file);
      if (admitted) { next = admitted; changed = true; }
    }
    return changed ? { ...current, [activeSessionId]: next } : current;
  });
}

/** Admit a newly uploaded attachment's File, bounded to the newest
 * `PREVIEW_IMAGE_MAX_FILES`. Returns the same map when nothing changed. */
export function admitPastedImageFile(
  kept: ReadonlyMap<string, File>,
  attachmentId: string,
  file: File | undefined,
): Map<string, File> | null {
  if (!file || !isPreviewableImageFile(file)) return null;
  const next = new Map(kept);
  next.delete(attachmentId);
  next.set(attachmentId, file);
  while (next.size > PREVIEW_IMAGE_MAX_FILES) {
    const oldest = next.keys().next().value;
    if (oldest === undefined) break;
    next.delete(oldest);
  }
  return next;
}
