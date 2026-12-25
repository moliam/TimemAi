export type FrameScheduler = (callback: () => void) => number;
export type FrameCanceller = (handle: number) => void;

export interface FrameEventQueueOptions<T> {
  consume: (items: readonly T[]) => void;
  schedule?: FrameScheduler;
  cancel?: FrameCanceller;
  now?: () => number;
  maxBatch?: number;
  budgetMs?: number;
}

export interface FrameEventQueue<T> {
  enqueue(item: T, flushImmediately?: boolean): void;
  dispose(): void;
  pending(): number;
}

export function createFrameEventQueue<T>({
  consume,
  schedule = (callback) => requestAnimationFrame(callback),
  cancel = (handle) => cancelAnimationFrame(handle),
  now = () => performance.now(),
  maxBatch = 24,
  budgetMs = 6,
}: FrameEventQueueOptions<T>): FrameEventQueue<T> {
  // Items are consumed in FIFO order with a read cursor instead of `shift()`:
  // draining a 50k burst in 24-item batches with `shift()` moves ~n²/2
  // elements and monopolizes the main thread. The consumed prefix is released
  // in one amortized step once it outgrows the live tail.
  const queue: (T | undefined)[] = [];
  let head = 0;
  let scheduled: number | null = null;
  let disposed = false;
  let fallback: ReturnType<typeof setTimeout> | null = null;

  const cancelFlush = () => {
    if (scheduled !== null) cancel(scheduled);
    if (fallback !== null) clearTimeout(fallback);
    scheduled = null;
    fallback = null;
  };

  const requestFlush = () => {
    if (disposed || scheduled !== null) return;
    scheduled = schedule(flush);
    // Animation frames may stop in a hidden tab or without a working display
    // link. Host snapshots and paged replies must still advance. Race one
    // cancellable timer per pending batch, not a permanent polling loop.
    fallback = setTimeout(flush, 100);
  };

  const flush = () => {
    cancelFlush();
    if (disposed || head >= queue.length) return;
    const started = now();
    const batch: T[] = [];
    while (head < queue.length && batch.length < maxBatch) {
      batch.push(queue[head]!);
      queue[head] = undefined; // Release consumed payloads even while the tail grows.
      head += 1;
      if (batch.length > 0 && now() - started >= budgetMs) break;
    }
    if (head > queue.length - head) {
      queue.splice(0, head);
      head = 0;
    }
    consume(batch);
    if (head < queue.length) requestFlush();
  };

  return {
    enqueue(item, flushImmediately = false) {
      if (disposed) return;
      queue.push(item);
      if (flushImmediately) {
        // Make the first live update visible without waiting for the next frame,
        // but preserve the normal batch/time budget for any accumulated burst.
        // Synchronously draining the whole queue can monopolize the browser main
        // thread when model and action events arrive together.
        flush();
      } else {
        requestFlush();
      }
    },
    dispose() {
      disposed = true;
      queue.length = 0;
      head = 0;
      cancelFlush();
    },
    pending: () => queue.length - head,
  };
}

// Shared by a single socket's serial decoder and its animation-frame consumer.
export function inboundBudget(limit = 64 * 1024 * 1024, slots = 4096) {
  let used = 0;
  let pending = 0;
  return {
    reserve(size: number) {
      if (pending >= slots || used + size > limit) return false;
      used += size;
      pending++;
      return true;
    },
    release(size: number) {
      used -= size;
      pending--;
    },
  };
}
