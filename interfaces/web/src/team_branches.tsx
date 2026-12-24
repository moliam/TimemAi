import { memo } from "react";

// One stroke for the whole team, outside the draggable / clipped row surfaces.
// Each equal grid track maps to 24 viewBox units, not a measured pixel height.
export const TeamBranches = memo(function TeamBranches({ rows }: { rows: number }) {
  if (!rows) return null;
  const step = 24;
  const height = rows * step;
  const lastCenter = height - step / 2;
  // The spine flows directly into the last elbow. Earlier elbows start tangent
  // to that same spine, so there are no adjacent stroke ends to line up.
  const elbow = "q0 7 7 7h3";
  let path = `M1 1V${lastCenter - 7}${elbow}`;
  for (let center = step / 2; center < lastCenter; center += step) {
    path += `M1 ${center - 7}${elbow}`;
  }
  return (
    <svg
      className="session-team-branches"
      aria-hidden="true"
      width="12"
      height="100%"
      viewBox={`0 0 12 ${height}`}
      preserveAspectRatio="none"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.25}
      strokeLinecap="round"
    >
      <path d={path} />
    </svg>
  );
});
