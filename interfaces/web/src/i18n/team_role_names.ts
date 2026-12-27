// The names the Host gives team members, verbatim (`管理员-1`, `Worker-2`, …):
// fixed product data in the Host's own language, not UI wording, so a client
// in another locale still previews exactly what the Host will write. Keep in
// step with the Host's role display names.
import type { TeamRole } from "../protocol";

export const HOST_ROLE_NAME: Record<TeamRole, string> = {
  admin: "管理员",
  aesthetic: "审美家",
  worker: "Worker",
  quality: "质安员",
};
