import type { renderDiagram } from "./mermaid_render";

export type Diagram = Awaited<ReturnType<typeof renderDiagram>>;
type Receive = (image: Diagram | null) => void;
type Job = { source: string; dark: boolean; listeners: Set<Receive>; worker?: Worker; timeout?: number };

// A page-local result cache, never a cache of approvals. Only the caller can
// resolve a confirmed SVG in the current turn. Account for UTF-16 keys + URLs.
const MAX_BYTES = 4 * 1024 * 1024;
const cache = new Map<string, { image: Diagram | null; bytes: number }>();
let bytes = 0;
function remember(key: string, image: Diagram | null) {
  const size = 2 * (key.length + (image?.src.length ?? 0));
  if (size > MAX_BYTES) return;
  while (cache.size >= 24 || bytes + size > MAX_BYTES) {
    const oldest = cache.keys().next().value!;
    bytes -= cache.get(oldest)!.bytes;
    cache.delete(oldest);
  }
  cache.set(key, { image, bytes: size });
  bytes += size;
}

// Jobs are shared across all mounted turns. Cancel the last subscription,
// including a queued job, before draining other work in the same batch.
const jobs = new Map<string, Job>();
let running = 0;
function finish(key: string, job: Job, result?: Diagram | null, cacheable = false) {
  if (jobs.get(key) !== job) return;
  jobs.delete(key);
  if (job.worker) {
    clearTimeout(job.timeout);
    job.worker.terminate();
    running--;
  }
  if (result !== undefined) {
    if (cacheable) remember(key, result);
    for (const receive of job.listeners) receive(result);
  }
  job.listeners.clear();
  if (jobs.size > running) queueMicrotask(drain);
}
function drain() {
  for (const [key, job] of jobs) {
    if (running >= 2 || document.hidden) return;
    if (job.worker) continue;
    try {
      const worker = new Worker(new URL("./mermaid.worker.ts", import.meta.url), { type: "module" });
      job.worker = worker;
      running++;
      job.timeout = window.setTimeout(() => finish(key, job, null), 5000);
      worker.onmessage = ({ data }: MessageEvent<Diagram | null>) => finish(key, job, data, true);
      worker.onerror = worker.onmessageerror = () => finish(key, job, null);
      worker.postMessage({ source: job.source, dark: job.dark });
    } catch {
      finish(key, job, null);
    }
  }
}

const done = () => {};
export function requestDiagram(source: string, format: boolean | { width: number; height: number }, receive: Receive) {
  const key = typeof format === "boolean" ? (format ? "dark:" : "light:") + source : "svg:" + source;
  const hit = cache.get(key);
  if (hit) {
    cache.delete(key);
    cache.set(key, hit);
    receive(hit.image);
    return done;
  }
  if (typeof format !== "boolean") {
    const image = { src: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(source)}`, width: format.width, height: format.height };
    remember(key, image);
    receive(image);
    return done;
  }
  const pending = jobs.get(key);
  if ((!pending && jobs.size >= 18) || (pending && pending.listeners.size >= 32)) {
    receive(null);
    return done;
  }
  const job = pending ?? { source, dark: format, listeners: new Set<Receive>() };
  job.listeners.add(receive);
  if (!pending) {
    jobs.set(key, job);
    drain();
  }
  return () => {
    job.listeners.delete(receive);
    if (!job.listeners.size) finish(key, job);
  };
}
