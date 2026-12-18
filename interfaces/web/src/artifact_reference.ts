export function isArtifactId(id: unknown): id is string {
  return typeof id === "string" && /^art_[0-9a-f]{32}$/.test(id);
}
