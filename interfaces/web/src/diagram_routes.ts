// Score the layout engine's routes, not serialized SVG markup. Collinear
// waypoints (including group boundaries) are not turns. Endpoints that just
// meet are not crossings. No edge, label, port or user source is rewritten.
type Point = { x: number; y: number };
type Run = { fixed: number; lo: number; hi: number; edge: number };
export type Routes = { edges: number; crossings: number; bends: number; detours: number; excess: number; length: number };

export function measureRoutes(edges: Iterable<{ points: Point[] }>): Routes | undefined {
  const horizontal: Run[] = [], vertical: Run[] = [];
  let count = 0, length = 0, bends = 0, excess = 0, detours = 0, crossings = 0, work = 0;
  for (const { points } of edges) {
    if (++count > 160 || (work += points.length) > 2400) return;
    let distance = 0, turns = 0;
    let last: "h" | "v" | undefined;
    for (let i = 1; i < points.length; i++) {
      const a = points[i - 1], b = points[i];
      const dx = Math.abs(b.x - a.x), dy = Math.abs(b.y - a.y);
      if (dx + dy < 0.01) continue;
      // Curved or diagonal connectors are not orthogonal runs. Keep the
      // original render instead of making an unsupported quality claim.
      if (dx > 0.01 && dy > 0.01) return;
      const axis = dx > dy ? "h" : "v";
      const [start, end, fixed, list] = axis === "h" ? [a.x, b.x, a.y, horizontal] as const : [a.y, b.y, a.x, vertical] as const;
      const previous = list.at(-1);
      if (last === axis && previous) {
        previous.lo = Math.min(previous.lo, end);
        previous.hi = Math.max(previous.hi, end);
      } else {
        list.push({ fixed, lo: Math.min(start, end), hi: Math.max(start, end), edge: count });
        if (last) turns++;
      }
      distance += dx + dy;
      last = axis;
    }
    if (!last) continue;
    const a = points[0], b = points[points.length - 1];
    const direct = Math.abs(a.x - b.x) + Math.abs(a.y - b.y);
    const extra = Math.max(0, distance - direct);
    if (extra > Math.max(32, direct * 0.25)) detours++;
    length += distance;
    excess += extra;
    bends += turns;
  }
  if (horizontal.length * vertical.length > 160_000) return;
  for (const h of horizontal) for (const v of vertical) {
    if (h.edge !== v.edge && v.fixed > h.lo && v.fixed < h.hi && h.fixed > v.lo && h.fixed < v.hi) crossings++;
  }
  return { edges: count, crossings, bends, detours, length: Math.round(length), excess: Math.round(excess) };
}

export function clearerRoutes(next: Routes, old: Routes) {
  if (next.edges !== old.edges || next.crossings > old.crossings || next.bends > old.bends ||
      next.detours > old.detours || next.excess > old.excess || next.length > old.length) return false;
  return next.crossings < old.crossings || next.detours < old.detours || next.bends < old.bends ||
    next.excess + 24 < old.excess || next.length < 0.9 * old.length;
}
