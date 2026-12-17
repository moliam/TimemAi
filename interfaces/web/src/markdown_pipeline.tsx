import { memo } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import { remarkRescueBold } from "./markdown_bold";
import { remarkTrimAutolinkPunctuation } from "./markdown_autolink";
import { CodeBlock, remarkMermaid, textFromNode } from "./markdown_render";
import { heavyRehypePlugins } from "./markdown_plugins";
import { normalizeMarkdownMath } from "./markdown_math";
import { extractMarkdownOutline, markdownHeadingId } from "./markdown_outline";
import { safeMarkdownImageUrl } from "./markdown_security";
import { MarkdownLink } from "./file_links";

// Full synchronous markdown pipeline including heavy rehype plugins. Used by
// tests (renderToStaticMarkup cannot await lazy chunks); production renders
// through MarkdownContent which loads the heavy plugins progressively.
export const MarkdownContentFull = memo(function MarkdownContentFull({ text, headingIdPrefix }: { text: string; headingIdPrefix?: string }) {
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
  return <div className="markdown-body"><ReactMarkdown
    remarkPlugins={[remarkGfm, remarkMath, remarkTrimAutolinkPunctuation, remarkRescueBold, remarkMermaid]}
    urlTransform={(url) => url}
    rehypePlugins={[...heavyRehypePlugins]}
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
  >{normalizeMarkdownMath(text)}</ReactMarkdown></div>;
});
