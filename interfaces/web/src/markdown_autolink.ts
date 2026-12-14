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

// An autolink literal has a single text child holding the visible address, and
// its source text is exactly that address (no `[`, `]`, `(`, `)` or `<`, `>`
// wrappers, no character-reference decoding). Explicit inline, reference and
// angle autolinks fail the source comparison and are left alone.
function autolinkLiteral(node: MdNode, source: string): { url: string; label: string } | null {
  if (node.type !== "link" || typeof node.url !== "string") return null;
  const text = node.children?.[0] ?? undefined;
  if (node.children?.length !== 1 || !text || text.type !== "text" || typeof text.value !== "string") {
    return null;
  }
  const start = node.position?.start.offset;
  const end = node.position?.end.offset;
  if (start === undefined || end === undefined) return null;
  return source.slice(start, end) === text.value ? { url: node.url, label: text.value } : null;
}

// Split at `cut` (an index in the visible label). `www.` and email literals
// carry a scheme in `url` (`http://`, `mailto:`) that is not part of the
// label; strip the same suffix from the url so the label stays untouched.
function splitAutolink(node: MdNode, url: string, label: string, cut: number): MdNode[] {
  const suffix = label.slice(cut);
  const cutUrl = firstUnicodePunctuation(url);
  const keptUrl =
    suffix.length > 0 && url.endsWith(suffix) && suffix.length < url.length
      ? url.slice(0, url.length - suffix.length)
      : url.slice(0, cutUrl > 0 ? cutUrl : cut);
  return [
    { ...node, url: keptUrl, children: [{ type: "text", value: label.slice(0, cut) }] },
    { type: "text", value: suffix },
  ];
}

function trimChildren(children: MdNode[], source: string): MdNode[] {
  const out: MdNode[] = [];
  for (const child of children) {
    const literal = autolinkLiteral(child, source);
    if (literal !== null) {
      const cut = firstUnicodePunctuation(literal.label);
      if (cut > 0) {
        out.push(...splitAutolink(child, literal.url, literal.label, cut));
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
