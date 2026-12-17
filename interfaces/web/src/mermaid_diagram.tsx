import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Maximize2, Minimize2, Minus, Plus, Scan } from "lucide-react";
import { useT } from "./i18n";
import type { renderDiagram } from "./mermaid_render";

type Diagram = Awaited<ReturnType<typeof renderDiagram>>;

// Only near-viewport blocks request a render. Limit work across restored turns,
// not just within a single message. Timeouts and unmounts release the worker.
const waiting = new Set<() => void>();
let running = 0;
function schedule(source: string, dark: boolean, receive: (value: Diagram | null) => void) {
  let worker: Worker | undefined;
  let timeout: number | undefined;
  function finish(value?: Diagram | null) {
    if (waiting.delete(start)) return;
    if (timeout === undefined) return;
    clearTimeout(timeout);
    timeout = undefined;
    worker?.terminate();
    running--;
    if (value !== undefined) receive(value);
    waiting.values().next().value?.();
  }
  function start() {
    waiting.delete(start);
    running++;
    timeout = window.setTimeout(() => finish(null), 5000);
    try {
      worker = new Worker(new URL("./mermaid.worker.ts", import.meta.url), { type: "module" });
      worker.onmessage = ({ data }: MessageEvent<Diagram | null>) => finish(data);
      worker.onerror = worker.onmessageerror = () => finish(null);
      worker.postMessage({ source, dark });
    } catch {
      finish(null);
    }
  }
  if (running < 2) start();
  else if (waiting.size < 16) waiting.add(start);
  else receive(null);
  return () => finish();
}

export function MermaidDiagram({ source, children }: { source: string; children: ReactNode }) {
  const t = useT();
  const container = useRef<HTMLDivElement>(null);
  const [image, setImage] = useState<Diagram | null>();
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (source.length > 12000 || !source.trim()) {
      setImage(null);
      return;
    }
    let cancel: (() => void) | undefined;
    const root = document.documentElement;
    let lastDark: boolean | undefined;
    const render = () => {
      const dark = root.dataset.theme !== "light";
      if (lastDark === dark) return;
      lastDark = dark;
      cancel?.();
      cancel = schedule(source, dark, setImage);
    };
    const theme = new MutationObserver(render);
    const visible = new IntersectionObserver(entries => {
      if (!entries[entries.length - 1]?.isIntersecting) {
        theme.disconnect();
        return;
      }
      theme.observe(root, { attributes: true, attributeFilter: ["data-theme"] });
      render();
    }, { rootMargin: "300px" });
    visible.observe(container.current!);
    return () => { visible.disconnect(); theme.disconnect(); cancel?.(); };
  }, [source]);
  const onError = () => setImage(null);
  return <div className="mermaid-diagram" ref={container} aria-busy={image === undefined}>
    {image ? <DiagramViewer image={image} onError={onError} onMaximize={() => setMaximized(true)}>
      {children}
    </DiagramViewer> : <>
      <span className="mermaid-status">{image === null ? t("diagram.fallback") : t("diagram.loading")}</span>
      {children}
    </>}
    {image && maximized && <DiagramFullscreen image={image} onError={onError} onExit={() => setMaximized(false)} />}
  </div>;
}

// A fit is a mode, not a minimum zoom. Very long diagrams must still fit on
// narrow screens, and an explicit 100% must always show the original size.
export function diagramScales(image: Pick<Diagram, "width" | "height">, width: number, height: number, full: boolean) {
  const fit = Math.min(width / image.width, height / image.height, full ? 4 : 1);
  const max = Math.min(8, 16384 / Math.max(image.width, image.height), Math.sqrt(32_000_000 / (image.width * image.height)));
  return { fit: Math.min(fit, max), min: Math.min(0.1, fit / 2), max };
}

type ViewerProps = { image: Diagram; onError: () => void };

function DiagramViewer({ image, onError, onMaximize, full = false, children }: ViewerProps & {
  onMaximize: () => void;
  full?: boolean;
  children?: ReactNode;
}) {
  const t = useT();
  const [showSource, setShowSource] = useState(false);
  const viewport = useRef<HTMLDivElement>(null);
  const [zoom, setZoom] = useState<number | null>(null);
  const [size, setSize] = useState({ width: 1, height: 1 });
  useLayoutEffect(() => {
    const view = viewport.current;
    if (!view) return;
    // Measure the stable outer box, not the image or its scrollbars.
    const measure = () => {
      const width = view.offsetWidth, height = view.offsetHeight;
      if (width && height) setSize({ width, height });
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(view, { box: "border-box" });
    return () => observer.disconnect();
  }, [showSource]);
  const { fit, min, max } = diagramScales(image, size.width, size.height, full);
  const scale = zoom ?? fit;
  const center = useRef({ x: 0.5, y: 0.5 });
  function changeZoom(next: number | null, focus?: { x: number; y: number }) {
    const view = viewport.current!;
    center.current = focus ?? {
      x: (view.scrollLeft + view.clientWidth / 2) / view.scrollWidth,
      y: (view.scrollTop + view.clientHeight / 2) / view.scrollHeight,
    };
    setZoom(next === null ? null : Math.min(max, Math.max(min, next)));
  }
  useLayoutEffect(() => {
    const view = viewport.current;
    if (!view) return;
    view.scrollLeft = center.current.x * view.scrollWidth - view.clientWidth / 2;
    view.scrollTop = center.current.y * view.scrollHeight - view.clientHeight / 2;
  }, [scale, showSource]);

  const drag = useRef<{ x: number; y: number; left: number; top: number; moved: boolean } | null>(null);
  const toggleLabel = full ? t("diagram.exit") : t("diagram.fullscreen");
  const imageAction = scale > fit ? t("diagram.fit") : t("diagram.zoomIn");
  return <>
    <div className="mermaid-toolbar" role="group" aria-label={t("diagram.alt")}>
      {full ? <strong>{t("diagram.alt")}</strong> :
        <button type="button" className="mermaid-toggle" onClick={() => setShowSource(value => !value)}>
          {showSource ? t("diagram.preview") : t("diagram.source")}
        </button>}
      {!showSource && <div className="mermaid-controls">
        <button type="button" className="mermaid-minus" disabled={scale <= min} title={t("diagram.zoomOut")}
          aria-label={t("diagram.zoomOut")} onClick={() => changeZoom(scale / 1.25)}><Minus size={16} /></button>
        <button type="button" className="mermaid-scale" title={t("diagram.actual")} aria-label={t("diagram.actual")}
          onClick={() => changeZoom(1)}>{Math.round(scale * 100)}%</button>
        <button type="button" className="mermaid-plus" disabled={scale >= max} title={t("diagram.zoomIn")}
          aria-label={t("diagram.zoomIn")} onClick={() => changeZoom(scale * 1.25)}><Plus size={16} /></button>
        <button type="button" className="mermaid-fit" title={t("diagram.fit")} aria-label={t("diagram.fit")}
          aria-pressed={zoom === null} onClick={() => changeZoom(null)}><Scan size={16} /></button>
        <button type="button" className="mermaid-maximize" title={toggleLabel} aria-label={toggleLabel} onClick={onMaximize}>
          {full ? <Minimize2 size={16} /> : <Maximize2 size={16} />}
        </button>
      </div>}
    </div>
    {showSource ? children : <div ref={viewport} className="mermaid-viewport" tabIndex={0}
      style={full ? undefined : { aspectRatio: `${image.width} / ${image.height}`, maxHeight: `min(65dvh, 640px, ${image.height}px)` }}>
      <button type="button" className="mermaid-canvas" aria-label={`${t("diagram.alt")} · ${imageAction}`}
        style={{ width: image.width * scale, height: image.height * scale, cursor: scale > fit ? "zoom-out" : "zoom-in" }}
        onClick={event => {
          if (event.detail && drag.current?.moved) return;
          if (scale > fit) return changeZoom(null);
          // Bring the selected detail into view, even on a very wide chart.
          const rect = event.currentTarget.getBoundingClientRect();
          changeZoom(Math.max(1, fit * 1.5), event.detail ? {
            x: (event.clientX - rect.left) / rect.width,
            y: (event.clientY - rect.top) / rect.height,
          } : undefined);
        }}
        onPointerDown={event => {
          drag.current = null;
          const view = viewport.current!;
          if (event.pointerType !== "mouse" || event.button !== 0 ||
              (view.scrollWidth <= view.clientWidth && view.scrollHeight <= view.clientHeight)) return;
          event.currentTarget.setPointerCapture(event.pointerId);
          drag.current = { x: event.clientX, y: event.clientY, left: view.scrollLeft, top: view.scrollTop, moved: false };
        }}
        onPointerMove={event => {
          const start = drag.current;
          if (!start || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
          const dx = start.x - event.clientX, dy = start.y - event.clientY;
          if (!start.moved && Math.hypot(dx, dy) < 4) return;
          start.moved = true;
          viewport.current!.scrollTo(start.left + dx, start.top + dy);
        }}>
        <img src={image.src} alt={t("diagram.alt")} draggable={false} onError={onError} />
      </button>
    </div>}
  </>;
}

// Keep the inline viewport mounted so exiting restores its zoom and pan. The
// modal also provides a full-window viewer if native fullscreen is unavailable.
function DiagramFullscreen({ image, onError, onExit }: ViewerProps & { onExit: () => void }) {
  const t = useT();
  const dialog = useRef<HTMLDialogElement>(null);
  const surfaceRef = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  useLayoutEffect(() => {
    const node = dialog.current!;
    node.showModal();
    // A closed dialog has no measurable layout. Mount its viewer only once
    // the top layer is visible, so the first paint already uses the real fit.
    setOpen(true);
    const surface = surfaceRef.current!;
    const changed = () => {
      if (document.fullscreenElement !== surface) node.close();
    };
    if (document.fullscreenEnabled && !document.fullscreenElement && navigator.userActivation?.isActive) {
      surface.addEventListener("fullscreenchange", changed);
      void surface.requestFullscreen().catch(() => {
        // The browser denied native fullscreen. Keep the modal fully usable.
        surface.removeEventListener("fullscreenchange", changed);
      });
    }
    return () => {
      surface.removeEventListener("fullscreenchange", changed);
      node.close();
    };
  }, []);
  return createPortal(<dialog ref={dialog} className="mermaid-fullscreen" aria-label={t("diagram.alt")}
    onClose={onExit} onKeyDown={event => event.stopPropagation()}>
    <div ref={surfaceRef} className="mermaid-surface">
      {open && <DiagramViewer full image={image} onError={onError} onMaximize={() => dialog.current?.close()} />}
    </div>
  </dialog>, document.body);
}
