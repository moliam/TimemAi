import {
  createContext,
  useContext,
  useMemo,
  type AnchorHTMLAttributes,
  type MouseEvent,
  type ReactNode,
} from "react";
import { getLocale, t, useT } from "./i18n";
import { safeMarkdownLinkUrl } from "./markdown_security";

type FileLinkContextValue = {
  sessionId: string;
  cwd?: string;
  token?: string;
};

const FileLinkContext = createContext<FileLinkContextValue | null>(null);

export function FileLinkProvider({
  sessionId,
  cwd,
  token,
  children,
}: FileLinkContextValue & { children: ReactNode }) {
  const value = useMemo(
    () => ({ sessionId, cwd, token }),
    [sessionId, cwd, token],
  );
  return (
    <FileLinkContext.Provider value={value}>
      {children}
    </FileLinkContext.Provider>
  );
}

function normalizedCwd(cwd?: string) {
  return (cwd ?? "").replace(/\\/g, "/").replace(/\/+$/, "");
}

function filePathExtension(path: string) {
  const clean = path.split(/[?#]/, 1)[0] ?? "";
  const name = clean.slice(clean.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  if (dot < 0) return "";
  if (dot === 0) return name.length > 1 ? name.slice(1) : "";
  return name.slice(dot + 1);
}

function decodedPath(path: string) {
  try {
    return decodeURIComponent(path);
  } catch {
    return path;
  }
}

const BUILD_FILENAME = /^(?:Dockerfile|Containerfile|Makefile|GNUmakefile|Rakefile|Gemfile)$/i;
const URL_SCHEME = /^[A-Za-z][A-Za-z0-9+.-]*:/;

// A literal colon suffix is a source position; an encoded colon belongs to
// the filename. Never split the drive prefix or a URL authority (host:port).
const SOURCE_POSITION = /:([1-9]\d{0,8})(?::[1-9]\d{0,8})?$/;

function pathWithoutSuffix(path: string) {
  return (path.split(/[?#]/, 1)[0] ?? path).replace(SOURCE_POSITION, "");
}

function looksLikeAbsoluteFile(path: string) {
  if (!path.startsWith("/") || path.startsWith("//")) return false;
  if (/^\/(api|assets|ws)(\/|$)/.test(path)) return false;
  return filePathExtension(path) !== "";
}

/**
 * Returns the host-side path for a Markdown link that points at a local file.
 * `file://` links are explicit; plain absolute paths are accepted when they
 * are under the session CWD or clearly look like a file. App routes such as
 * `/docs` remain normal browser links.
 */
export function localFileTarget(href: string | undefined, cwd?: string) {
  const value = href?.trim();
  if (!value) return undefined;

  if (/^file:/i.test(value)) {
    try {
      const url = new URL(value);
      if (url.protocol.toLowerCase() !== "file:") return undefined;
      if (url.host && url.host !== "localhost" && url.host !== "127.0.0.1") {
        return undefined;
      }
      let path = decodedPath(pathWithoutSuffix(url.pathname));
      if (/^\/[A-Za-z]:\//.test(path)) path = path.slice(1);
      return path || undefined;
    } catch {
      return undefined;
    }
  }

  if (/^[A-Za-z]:[\\/]/.test(value)) {
    return decodedPath(pathWithoutSuffix(value).replace(/\\/g, "/"));
  }

  const rawPath = pathWithoutSuffix(value);
  const cleanValue = decodedPath(rawPath);
  const base = normalizedCwd(cwd);
  if (cleanValue.startsWith("/")) {
    if (base && (cleanValue === base || cleanValue.startsWith(`${base}/`))) {
      return cleanValue;
    }
    return looksLikeAbsoluteFile(cleanValue) ? cleanValue : undefined;
  }

  if (value.startsWith("#") || value.startsWith("//")) return undefined;
  if (URL_SCHEME.test(rawPath)) return undefined;
  if (!cleanValue) return undefined;
  if (value.startsWith("./") || value.startsWith("../")) return cleanValue;
  // A single relative name can be an extensionless script. A line anchor
  // disambiguates it, but a colon alone could also introduce a URL scheme.
  if (
    cleanValue.includes("/") ||
    filePathExtension(cleanValue) !== "" ||
    BUILD_FILENAME.test(cleanValue) ||
    (!URL_SCHEME.test(value) && previewLineFragment(value))
  ) {
    return cleanValue;
  }
  return undefined;
}

// Only a positive, bounded line number can travel to the ticket URL. Never
// forward the original URL's query, arbitrary fragment or workspace path.
export function previewLineFragment(href: string | undefined): string {
  const value = href?.trim() ?? "";
  const hash = value.indexOf("#");
  const position = hash >= 0
    ? /^#L([1-9]\d{0,8})$/i.exec(value.slice(hash))
    : SOURCE_POSITION.exec(value.split("?", 1)[0] ?? "");
  return position ? `#L${position[1]}` : "";
}

function writePopupMessage(
  popup: Window,
  title: string,
  message: string,
) {
  try {
    popup.document.title = title;
    const body = popup.document.body;
    body.replaceChildren();
    const light = document.documentElement.dataset.theme === "light";
    body.style.cssText = `margin:0;padding:32px;background:${light ? "#f4f7fa" : "#0c1117"};color:${light ? "#182531" : "#d8e0e5"};font:14px/1.6 ui-sans-serif,system-ui,sans-serif`;
    const heading = popup.document.createElement("h1");
    heading.textContent = title;
    heading.style.cssText = "font-size:18px;margin:0 0 8px";
    const detail = popup.document.createElement("p");
    detail.textContent = message;
    detail.style.cssText = "margin:0;opacity:.8";
    body.append(heading, detail);
  } catch {
    popup.close();
  }
}

type MarkdownLinkProps = Omit<AnchorHTMLAttributes<HTMLAnchorElement>, "href"> & {
  href?: string;
};

// GFM autolinks and hand-written bare URLs use the address as the label. Those
// already read as destinations, so the outbound marker would only add noise.
const ADDRESS_LABEL = /^https?:\/\/\S+$/i;

function labelIsAddress(children: ReactNode): boolean {
  if (typeof children === "string") return ADDRESS_LABEL.test(children.trim());
  return (
    Array.isArray(children) &&
    children.length === 1 &&
    typeof children[0] === "string" &&
    ADDRESS_LABEL.test(children[0].trim())
  );
}

export function MarkdownLink({ href, children, ...props }: MarkdownLinkProps) {
  useT();
  const context = useContext(FileLinkContext);
  const localTarget = localFileTarget(href, context?.cwd);
  const sessionId = context?.sessionId?.trim();
  if (localTarget && sessionId) {
    return (
      <LocalFileLink {...props} href={href} targetPath={localTarget} sessionId={sessionId} token={context?.token}>
        {children}
      </LocalFileLink>
    );
  }
  const safeHref = safeMarkdownLinkUrl(href);
  const className = [
    "markdown-external-link",
    labelIsAddress(children) ? "markdown-address-link" : null,
    props.className,
  ]
    .filter(Boolean)
    .join(" ");
  return safeHref ? (
    <a
      {...props}
      className={className}
      href={safeHref}
      target="_blank"
      rel="noopener noreferrer"
    >
      {children}
    </a>
  ) : (
    <span {...props}>{children}</span>
  );
}

function LocalFileLink({
  targetPath,
  sessionId,
  token,
  href,
  children,
  ...props
}: MarkdownLinkProps & {
  targetPath: string;
  sessionId: string;
  token?: string;
}) {
  const openPreview = async (event: MouseEvent<HTMLAnchorElement>) => {
    event.preventDefault();
    const popup = window.open("", "_blank");
    if (popup) {
      popup.opener = null;
      writePopupMessage(
        popup,
        t("tools.localFilePreviewTitle"),
        t("tools.localFilePreviewCreating"),
      );
    }
    try {
      const params = new URLSearchParams({ session_id: sessionId });
      if (token) params.set("token", token);
      const response = await fetch(`/api/file-preview-links?${params.toString()}`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ session_id: sessionId, path: targetPath }),
      });
      const payload = (await response.json().catch(() => null)) as
        | { url?: string; error?: string }
        | null;
      if (!response.ok || !payload?.url) {
        throw new Error(payload?.error ?? "file_preview_link_failed");
      }
      const preview = new URL(payload.url, window.location.origin);
      const theme = document.documentElement.dataset.theme;
      if (theme === "light" || theme === "dark") preview.searchParams.set("theme", theme);
      preview.searchParams.set("lang", getLocale());
      const fragment = previewLineFragment(href);
      if (fragment) {
        // The Host needs the number to select the right page of a long file;
        // the browser handles scrolling within that page without scripts.
        preview.searchParams.set("line", fragment.slice(2));
        preview.hash = fragment;
      }
      if (popup) popup.location.replace(preview.href);
      else window.location.assign(preview.href);
    } catch (error) {
      const message =
        error instanceof Error
          ? error.message
          : t("tools.localFilePreviewFailed");
      if (popup) {
        writePopupMessage(
          popup,
          t("tools.localFilePreviewFailedTitle"),
          `${t("tools.localFilePreviewFailed")} (${message})`,
        );
      } else {
        window.alert(`${t("tools.localFilePreviewFailed")} (${message})`);
      }
    }
  };

  return (
    <a
      {...props}
      href="#"
      className={["markdown-local-file-link", props.className]
        .filter(Boolean)
        .join(" ")}
      data-local-file={targetPath}
      title={t("tools.localFilePreviewTitle")}
      onClick={openPreview}
      rel="noopener noreferrer"
    >
      {children}
    </a>
  );
}
