// CommonMark's delimiter rules reject a closing `**` that follows punctuation
// and is followed by a non-space, non-punctuation character, so the very
// common CJK (and ASCII) habit of ending a bolded sentence with its period
// and continuing without a space — `**对。**更准确的结论是`, `**Correct.**Next`,
// `**(对)**GEMM`, `**对！**GEMM` — renders the asterisks verbatim. GFM table
// cells hit the same rule, which is where users notice it most.
//
// After the standard parse, such a pair survives as literal `**…**` inside a
// single text node (the parser produced no `strong`). This remark plugin
// re-pairs exactly those leftovers into `strong` nodes. It never touches text
// the parser already accepted, code, or unpaired/space-padded markers, so the
// output is identical to CommonMark everywhere CommonMark already worked.
//
// Triple-star bold+italic leftovers (`***对。***更`) stay fully literal: their
// markers are adjacent asterisk runs the parser left verbatim, and re-pairing
// two asterisks out of each run would surface stray `*` characters around a
// mangled bold. The strict boundaries below therefore require each `**` to be
// a standalone run and the content to start/end outside the marker asterisks.

interface MdBoldNode {
  type: string;
  value?: string;
  children?: MdBoldNode[];
}

const LEFTOVER_BOLD = /(?<!\*)\*\*(?!\*)(?=[^\s*])((?:(?!\*\*).)+?)(?<![\s*])\*\*(?!\*)/g;

function rescueChildren(children: MdBoldNode[]): MdBoldNode[] {
  const out: MdBoldNode[] = [];
  for (const child of children) {
    if (child.type === "text" && typeof child.value === "string" && child.value.includes("**")) {
      let last = 0;
      for (const match of child.value.matchAll(LEFTOVER_BOLD)) {
        const start = match.index ?? 0;
        if (start > last) out.push({ type: "text", value: child.value.slice(last, start) });
        out.push({ type: "strong", children: [{ type: "text", value: match[1] }] });
        last = start + match[0].length;
      }
      if (last === 0) {
        out.push(child);
      } else {
        if (last < child.value.length) out.push({ type: "text", value: child.value.slice(last) });
      }
      continue;
    }
    out.push(child.children ? { ...child, children: rescueChildren(child.children) } : child);
  }
  return out;
}

// Phrasing containers only: paragraph (also the root of a table cell), heading
// and link/bold/etc. inner phrasing. Code nodes carry no children and are
// skipped, so fenced and inline code keep literal asterisks.
export function remarkRescueBold() {
  return (tree: MdBoldNode) => {
    tree.children = rescueChildren(tree.children ?? []);
  };
}
