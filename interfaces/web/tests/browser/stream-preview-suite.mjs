import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

// Serial: the actual-product harness owns a fixed loopback port and cleans up
// its temporary Host, fake model, Chrome, and MEM before the next scenario.
function run(file, env = {}) {
  const result = spawnSync(process.execPath, [fileURLToPath(new URL(file, import.meta.url))], {
    env: { ...process.env, ...env },
    stdio: "inherit",
  });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}
run("tool-presentation-e2e.mjs");
run("stream-preview-acceptance.mjs");
run("stream-preview-product.mjs", { STREAM_PREVIEW_PROTOCOL: "native", STREAM_PREVIEW_SCENARIO: "timem-aboutme" });
run("stream-preview-product.mjs", { STREAM_PREVIEW_PROTOCOL: "native", STREAM_PREVIEW_SCENARIO: "diagram" });
for (const protocol of ["xml", "json", "native"]) {
  run("stream-preview-product.mjs", {
    STREAM_PREVIEW_PROTOCOL: protocol,
    STREAM_PREVIEW_SCENARIO: "normal",
  });
}
for (const scenario of ["invalid", "network", "stop", "supplement", "interaction", "tools"]) {
  run("stream-preview-product.mjs", {
    STREAM_PREVIEW_PROTOCOL: "xml",
    STREAM_PREVIEW_SCENARIO: scenario,
  });
}

for (const protocol of ["xml", "json", "native"]) {
  run("stream-preview-product.mjs", { STREAM_UI_MODE: "false", STREAM_PREVIEW_PROTOCOL: protocol, STREAM_PREVIEW_SCENARIO: "normal" });
}
run("stream-preview-product.mjs", { STREAM_UI_MODE: "false", STREAM_PREVIEW_PROTOCOL: "xml", STREAM_PREVIEW_SCENARIO: "tools" });

run("stream-preview-acceptance.mjs", { STREAM_CPU_BENCH: "1", TIMEM_PERF_GUARD: "1" });
