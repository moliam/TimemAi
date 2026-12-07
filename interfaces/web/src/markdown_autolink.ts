// GFM autolink literals (`https://example.com/a` written bare) end the URL at
// whitespace, EOF or a fixed list of ASCII punctuation only. Unicode
// punctuation is consulted for the domain but not for the path, so in CJK
// prose a bare URL swallows everything up to the next space:
// `已写入 https://li.feishu.cn/wiki/X（rev 9，8 章）` links to
// `…/X（rev`. Half-width punctuation behaves (`…/a (rev 9)`), full-width
// `（`, `，`, `。`, `）` do not. cmark-gfm has the same grammar, so this is
// the GFM behaviour rather than a parser defect.
//
// After the standard parse, this remark plugin cuts every autolink literal at
// the first non-ASCII Unicode punctuation or symbol (`\p{P}|\p{S}`, the same
// class the parser already uses to end the domain) and returns the remainder
// as plain text. It never touches explicit `[text](url)` or `<url>` links,
// URLs consisting only of ASCII, or paths that merely contain non-ASCII
// letters such as `https://example.com/文章`. Trailing ASCII punctuation in
// front of the cut (`…/a.（注）`) is kept, exactly as the parser keeps it when
// a space follows instead of a full-width mark.

interface MdNode {
  type: string;
  url?: string;
  value?: string;
  position?: { start: { offset?: number }; end: { offset?: number } };
  children?: MdNode[];
}

const UNICODE_PUNCTUATION = /\p{P}|\p{S}/u;

function firstUnicodePunctuation(url: string): number {
  for (const char of url) {
    if (char.codePointAt(0)! > 0x7f && UNICODE_PUNCTUATION.test(char)) return url.indexOf(char);
  }
  return -1;
}

// An autolink literal has a single text child holding the address itself, and
// its source text is exactly that address (no `[`, `]`, `(`, `)` or `<`, `>`
// wrappers, no character-reference decoding). Explicit inline, reference and
// angle autolinks fail the source comparison and are left alone.
function isAutolinkLiteral(node: MdNode, source: string): node is MdNode & { url: string } {
  if (node.type !== "link" || typeof node.url !== "string") return false;
  const text = node.children?.[0] ?? undefined;
  if (node.children?.length !== 1 || !text || text.type !== "text" || typeof text.value !== "string") return false;
  const start = node.position?.start.offset;
  const end = node.position?.end.offset;
  if (start === undefined || end === undefined) return false;
  return source.slice(start, end) === text.value;
}

function splitAutolink(node: MdNode & { url: string }, cut: number): MdNode[] {
  const url = node.url.slice(0, cut);
  return [
    { ...node, url, children: [{ type: "text", value: url }] },
    { type: "text", value: node.url.slice(cut) },
  ];
}

function trimChildren(children: MdNode[], source: string): MdNode[] {
  const out: MdNode[] = [];
  for (const child of children) {
    if (isAutolinkLiteral(child, source)) {
      const cut = firstUnicodePunctuation(child.url);
      if (cut > 0) {
        out.push(...splitAutolink(child, cut));
        continue;
      }
    }
    out.push(child.children ? { ...child, children: trimChildren(child.children, source) } : child);
  }
  return out;
}

export function remarkTrimAutolinkPunctuation() {
  return (tree: MdNode, file: { value?: unknown }) => {
    const source = typeof file.value === "string" ? file.value : "";
    if (!source) return;
    tree.children = trimChildren(tree.children ?? [], source);
  };
}
