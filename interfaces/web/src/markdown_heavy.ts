// Content gate for the heavy markdown enhancement chunk (highlight.js +
// KaTeX: several hundred KB of JS plus their vendor CSS). The input is the
// output of normalizeMarkdownMath, where currency dollars are already
// escaped, so any remaining $...$/$$ is a real math candidate. Escaped
// dollars are stripped again so leftover prose stays off the chunk. False
// positives (e.g. dollars inside inline code) merely load the chunk early;
// false negatives would show formula source text, so the patterns stay broad.
// A diagram fence isn't a highlight.js language. Don't download the entire
// enhancement chunk (and parse the answer twice) for diagrams alone. Only
// skip unambiguous fences; unfamiliar syntax still takes the normal path.
const CODE_FENCE = /^ {0,3}(`{3,}|~{3,})([^\r\n]*)/gm;
const DIAGRAM = /^[ \t]*(?:mermaid|timem-svg|timem-artifact)[ \t]*$/i;
const MATH_DELIMITER = /\$\$|\$[^\n$]+\$|\\\(|\\\[|\[\/(?:math|inline)\]/;

export function markdownNeedsHeavyEnhancement(normalizedMarkdown: string): boolean {
  let diagram = "";
  for (const [, marker, info] of normalizedMarkdown.matchAll(CODE_FENCE)) {
    if (diagram && marker.startsWith(diagram) && !info.trim()) diagram = "";
    else if (!diagram && DIAGRAM.test(info)) diagram = marker;
    else return true;
  }
  return MATH_DELIMITER.test(normalizedMarkdown.replace(/\\\$/g, ""));
}
