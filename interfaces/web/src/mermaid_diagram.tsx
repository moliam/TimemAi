import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Maximize2, Minimize2, Minus, Plus, Scan } from "lucide-react";
import { useT } from "./i18n";
import { requestDiagram, type Diagram } from "./diagram_render";
import { observeDiagram } from "./diagram_visibility";

const MAX_MERMAID_LENGTH = 12000;
const MAX_PREVIEW_HEIGHT = 640;

// When skimming back and forth, keep the mounted image briefly. Long histories
// keep only geometry and viewer state offscreen, not an unbounded second cache.
export function useDiagram(source: string, width?: number, height?: number) {
  const container = useRef<HTMLDivElement>(null);
  const [image, setImage] = useState<Diagram | null>();
  useEffect(() => {
    const svg = width !== undefined && height !== undefined ? { width, height } : undefined;
    if (!svg && (source.length > MAX_MERMAID_LENGTH || !source.trim())) {
      setImage(null);
      return;
    }
    let release: number | undefined;
    let loaded: boolean | undefined;
    const disconnect = observeDiagram(container.current!, !svg, dark => {
      clearTimeout(release);
      const cancel = loaded === dark ? undefined : requestDiagram(source, svg ?? dark, result => {
        loaded = dark;
        setImage(result);
      });
      return () => {
        cancel?.();
        if (loaded === undefined) return;
        release = window.setTimeout(() => {
          loaded = undefined;
          setImage(current => current ? { ...current, src: "" } : current);
        }, 1500);
      };
    });
    return () => {
      disconnect();
      clearTimeout(release);
    };
  }, [source, width, height]);
  return { container, image, onError: () => setImage(null) };
}

// Reserve space before the visibility observer starts. The cap is a compact
// size hint, not a parser: never lay out a graph just to size its placeholder.
// A published reference has no source yet and keeps the same slot after fetch.
export function DiagramSlot({ mermaid, svgHeight, children }: {
  mermaid?: string; svgHeight?: number; children: ReactNode;
}) {
  // Allow the previous 65% / 640px image budget plus toolbar and padding.
  // Only short sources need a smaller hint; stop counting after 16 lines.
  const preview = mermaid !== undefined && mermaid.length <= MAX_MERMAID_LENGTH
    ? 128 + 32 * mermaid.split("\n", 16).length
    : Math.min(svgHeight ?? MAX_PREVIEW_HEIGHT, MAX_PREVIEW_HEIGHT);
  return <div className="diagram-slot" style={{ height: `calc(60px + clamp(160px, 65svh, ${preview}px))` }}>
    {children}
  </div>;
}

export function MermaidDiagram({ source, children }: { source: string; children: ReactNode }) {
  const t = useT();
  const { container, image, onError } = useDiagram(source);
  return <div className="mermaid-diagram" ref={container} aria-busy={image === undefined}>
    {image ? <DiagramImage image={image} onError={onError}>
      {children}
    </DiagramImage> : <>
      <span className="mermaid-status">{image === null ? t("diagram.fallback") : t("diagram.loading")}</span>
      {children}
    </>}
  </div>;
}

// A fit is a mode, not a minimum zoom. Very long diagrams must still fit on
// narrow screens, and an explicit 100% must always show the original size.
export function diagramScales(image: Pick<Diagram, "width" | "height">, width: number, height: number, full: boolean) {
  const fit = Math.min(width / image.width, height / image.height, full ? 4 : 1);
  const max = Math.min(8, 16384 / Math.max(image.width, image.height), Math.sqrt(32_000_000 / (image.width * image.height)));
  return { fit: Math.min(fit, max), min: Math.min(0.1, fit / 2), max };
}

type ViewerProps = { image: Diagram; onError: () => void; onLoad?: (image: HTMLImageElement) => void };

export function DiagramImage({ children, ...props }: ViewerProps & { children: ReactNode }) {
  const [maximized, setMaximized] = useState<Diagram>();
  return <>
    <DiagramViewer {...props} onMaximize={() => setMaximized(props.image)}>{children}</DiagramViewer>
    {maximized && <DiagramFullscreen {...props} image={maximized} onExit={() => setMaximized(undefined)} />}
  </>;
}

function DiagramViewer({ image, onError, onLoad, onMaximize, full = false, children }: ViewerProps & {
  onMaximize: () => void;
  full?: boolean;
  children?: ReactNode;
}) {
  const t = useT();
  const [showSource, setShowSource] = useState(false);
  const viewport = useRef<HTMLDivElement>(null);
  const loaded = !!image.src;
  const [zoom, setZoom] = useState<number | null>(null);
  const [size, setSize] = useState({ width: 1, height: 1 });
  useLayoutEffect(() => {
    const view = viewport.current;
    if (!view || !loaded) return;
    // Measure the stable outer box, not the image or its scrollbars.
    const measure = () => {
      const width = view.offsetWidth, height = view.offsetHeight;
      if (width && height) setSize(old => old.width === width && old.height === height ? old : { width, height });
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(view, { box: "border-box" });
    return () => observer.disconnect();
  }, [showSource, loaded]);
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
        <button type="button" className="mermaid-maximize" disabled={!loaded} title={toggleLabel} aria-label={toggleLabel} onClick={onMaximize}>
          {full ? <Minimize2 size={16} /> : <Maximize2 size={16} />}
        </button>
      </div>}
    </div>
    {showSource ? children : <div ref={viewport} className="mermaid-viewport" tabIndex={0}>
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
        {loaded && <img src={image.src} alt={t("diagram.alt")} draggable={false} onLoad={event => onLoad?.(event.currentTarget)} onError={onError} />}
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
