import { Children, isValidElement, memo, useEffect, useState, ReactNode } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import { remarkRescueBold } from "./markdown_bold";
import { remarkTrimAutolinkPunctuation } from "./markdown_autolink";
import { CheckCheck, Copy } from "lucide-react";
import { useTimedClipboardCopy } from "./clipboard_copy";
import { normalizeMarkdownMath } from "./markdown_math";
import { markdownNeedsHeavyEnhancement } from "./markdown_heavy";
import { extractMarkdownOutline, markdownHeadingId } from "./markdown_outline";
import { safeMarkdownImageUrl } from "./markdown_security";
import { MarkdownLink } from "./file_links";

// Heavy rehype plugins (highlight.js, KaTeX) load progressively: markdown
// text renders synchronously first, math highlighting/code colors enhance
// the same nodes once the plugin chunk arrives. Shared so every instance
// mounts the enhancement exactly once.
let heavyPluginsPromise: Promise<readonly unknown[]> | null = null;
let heavyPluginsLoaded: readonly unknown[] | null = null;
const heavyPluginWaiters: ((plugins: readonly unknown[]) => void)[] = [];

function loadHeavyPlugins() {
  if (heavyPluginsLoaded) return Promise.resolve(heavyPluginsLoaded);
  if (!heavyPluginsPromise) {
    heavyPluginsPromise = import("./markdown_plugins").then((module) => {
      heavyPluginsLoaded = module.heavyRehypePlugins;
      for (const waiter of heavyPluginWaiters.splice(0)) waiter(heavyPluginsLoaded);
      return heavyPluginsLoaded;
    });
  }
  return heavyPluginsPromise;
}

export const MarkdownContent = memo(function MarkdownContent({ text, headingIdPrefix }: { text: string; headingIdPrefix?: string }) {
  // Normalize once per text change; both the content gate below and the
  // rendered markdown below consume the same result.
  const normalized = normalizeMarkdownMath(text);
  // Content gate: only sessions whose markdown actually contains code fences
  // or math delimiters request the several-hundred-KB enhancement chunk.
  // Plain text never downloads highlight.js or KaTeX at all.
  const needsHeavy = markdownNeedsHeavyEnhancement(normalized);
  const [heavyPlugins, setHeavyPlugins] = useState<readonly unknown[] | null>(
    needsHeavy ? heavyPluginsLoaded : null,
  );
  useEffect(() => {
    if (!needsHeavy) return;
    if (heavyPluginsLoaded) {
      setHeavyPlugins(heavyPluginsLoaded);
      return;
    }
    let alive = true;
    heavyPluginWaiters.push((plugins) => { if (alive) setHeavyPlugins(plugins); });
    void loadHeavyPlugins();
    return () => { alive = false; };
  }, [needsHeavy]);
  const headingOccurrences = new Map<string, number>();
  const outlineIds = headingIdPrefix ? extractMarkdownOutline(text).map((item) => item.id) : [];
  let outlineIndex = 0;
  const sourceLines = headingIdPrefix ? text.split(/\r?\n/) : [];
  const heading = (level: 1 | 2 | 3) => ({ node, children, ...props }: React.HTMLAttributes<HTMLHeadingElement> & { node?: { position?: { start?: { line?: number } } } }) => {
    const sourceLine = sourceLines[(node?.position?.start?.line ?? 0) - 1] ?? "";
    const atxLevel = sourceLine.match(/^ {0,3}(#{1,6})(?:[ \t]|$)/)?.[1].length;
    const outlineId = atxLevel === level ? outlineIds[outlineIndex++] : undefined;
    const title = textFromNode(children).trim();
    const fallbackId = markdownHeadingId(title, headingOccurrences);
    const id = headingIdPrefix ? `${headingIdPrefix}-${outlineId ?? fallbackId}` : undefined;
    const Tag = `h${level}` as const;
    return <Tag {...props} id={id}>{children}</Tag>;
  };
  // The gate also scopes rendering: once plugins are loaded they stay cached
  // module-wide, but a plain-text render never passes them to the pipeline.
  const rehypePlugins = ((needsHeavy ? heavyPlugins : null) ?? []) as never[];
  return <div className="markdown-body"><ReactMarkdown
    remarkPlugins={[remarkGfm, remarkMath, remarkTrimAutolinkPunctuation, remarkRescueBold]}
    urlTransform={(url) => url}
    rehypePlugins={rehypePlugins}
    components={{
      h1: heading(1),
      h2: heading(2),
      h3: heading(3),
      a: ({ node: _node, href, ...props }) => (
        <MarkdownLink href={href} {...props} />
      ),
      img: ({ node: _node, src, alt, ...props }) => {
        const safeSrc = safeMarkdownImageUrl(src);
        return safeSrc ? <img {...props} src={safeSrc} alt={alt ?? ""}/> : null;
      },
      pre: CodeBlock,
      table: ({ node: _node, ...props }) => <div className="table-scroll"><table {...props}/></div>,
    }}
  >{normalized}</ReactMarkdown></div>;
});

export function CodeBlock({ children }: React.ComponentPropsWithoutRef<"pre">) {
  const child = Children.count(children) === 1 ? Children.only(children) : null;
  const className = isValidElement<{ className?: string }>(child) ? child.props.className ?? "" : "";
  const language = className.match(/(?:^|\s)language-([^\s]+)/)?.[1] ?? "text";
  const isPlainText = ["text", "plaintext", "txt"].includes(language.toLowerCase());
  const code = textFromNode(children).replace(/\n$/, "");
  const codeCopySubject = `${language} code`;
  const { copyState, copy, copyLabel, copyClass } = useTimedClipboardCopy(code, {
    idle: `Copy ${codeCopySubject}`,
    copied: `${codeCopySubject} copied`,
    failed: `Copy ${codeCopySubject} failed`,
  });
  return <figure className={`code-block${isPlainText ? " code-block-text" : ""}`}>
    <figcaption><span title={language}>{language}</span><button type="button" className={copyClass} onClick={() => void copy()} title={copyLabel} aria-label={copyLabel}>{copyState === "copied" ? <CheckCheck size={14}/> : <Copy size={14}/>}</button></figcaption>
    <pre>{children}</pre>
  </figure>;
}

export function textFromNode(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(textFromNode).join("");
  if (isValidElement<{ children?: ReactNode; alt?: string }>(node)) {
    if (typeof node.props.alt === "string") return node.props.alt;
    return textFromNode(node.props.children);
  }
  return "";
}
