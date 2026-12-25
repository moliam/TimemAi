# Manual Release Smoke

This checklist covers release evidence that is intentionally not part of
default CI because it depends on local browsers, terminal emulators,
credentials, or a disposable machine. Run the relevant rows before a broad
public release or when changing the touched surface.

Record the date, commit, host OS, and short result beside each row in the
release notes or PR summary.

## Web Browser Matrix

Run `timem` with a fake model server for deterministic behavior, then repeat a
short live-model-service turn only when credentials are intentionally available.

Required rows before a broad Web release:

| Browser | Scope | Acceptance |
|---|---|---|
| Chromium or Chrome | Baseline automated-equivalent smoke | Page opens from the local URL, access token works, Session0 appears, composer stays docked, one normal turn completes, final answer and token telemetry render, no body horizontal overflow at desktop and narrow mobile width. |
| Safari | Engine-specific manual smoke | Same as Chromium, plus reconnect after refresh keeps the session, local storage appearance preferences survive refresh, code blocks/tables render without layout breakage. |
| Firefox | Engine-specific manual smoke | Same as Chromium, plus WebSocket reconnect, scroll anchoring after older-history load, and attachment remove/submit behavior remain correct. |

### Endpoint import from CLI configs (automated real-binary check)

When the Model Endpoint import surface or wire event delivery changes, run the
real-binary browser acceptance in addition to unit tests:

```bash
cargo build -p timem
./target/debug/timem --space /tmp/timem-e2e-mem --no-open --port 23400 &
node interfaces/web/tests/browser/endpoint-import-e2e.mjs
```

It launches headless Chrome against the real host, walks Settings → Model
Endpoints → Import, scans a self-created Codex fixture directory including
profile overlays, asserts the redacted candidate previews (provider, model,
reasoning effort) reach the UI through the direct event path, imports them, and
asserts the authoritative endpoint list updates. The script is repeatable
against a persistent MEM workspace; it asserts relative growth rather than
absolute endpoint counts.

Suggested fake-model-server sequence:

1. Start `target/release/timem --no-open` with
   `TIMEM_BASE_URL=http://127.0.0.1:<fake-model-server-port>/v1`.
2. Submit one simple task.
3. Submit one action-producing task.
4. Rename the session.
5. Upload and remove one pending attachment.
6. Refresh the page and confirm state is not stale.
7. Narrow the window to a mobile width and confirm the composer remains usable.

The automated `scripts/web_runtime_lifecycle_smoke.sh` additionally proves that
the complete authenticated URL can be reused after independent page connections
close, and that a stopped runtime can immediately restart with the same data and
port. It also force-kills the shell process that launched Timem Web mode without
forwarding a shutdown signal, then verifies that the Web Host exits on its own
and immediately releases its port and per-memory ownership lock. A restart
intentionally rotates the token; the newly printed URL is the credential for the
new Host process.

The automated `scripts/web_public_runtime_smoke.sh` runs the same lifecycle in
explicit public mode. It verifies the advertised host, `0.0.0.0` bind report,
missing/invalid-token rejection, HttpOnly cookie reopen, authenticated API and
WebSocket hello, clean shutdown, same-port restart, and token rotation. A real
cross-machine browser row remains required when changing public networking.

## Terminal Emulator Matrix

Run the release binary in each target terminal when changing input, paste,
redraw, status, or cancellation code.

| Environment | Scope | Acceptance |
|---|---|---|
| iTerm2 | Interactive shell baseline | `/help`, `/config`, multiline paste, edited paste recovery, Ctrl+C/Esc cancel, and mid-turn supplement behave like the pseudo-TTY smoke. |
| Terminal.app | macOS default terminal | Same as iTerm2; no duplicate prompt rows or broken CJK/backspace behavior. |
| tmux | Multiplexer path | Bracketed paste, redraw, and Ctrl+C remain usable inside a pane; if broken, document the limitation before release. |
| SSH session | Remote pure shell path | Shell UI starts without desktop assumptions, paste/cancel works, and no Web-only behavior is required. |

## Clean-Machine Install

Use a disposable VM, container, or fresh user account.

Acceptance:

- `./install.sh` installs one `timem` executable plus a `timem-web` compatibility alias without
  requiring undocumented manual steps.
- Start with an older default Rust and a compatible numbered release. Run the
  checkout and one-line installers without a prefix. Confirm both use the installed
  release for fetch and build, `timem --help` succeeds, and the original default
  is unchanged. Repeat on Windows with x64 MSVC and `install.ps1`.
- With only an old toolchain, verify `TIMEM_SHELL_SKIP_RUST_INSTALL=1` fails
  before Cargo fetch. Unset the flag and confirm rustup adds a minimal compatible
  toolchain. Also exercise a fresh macOS/Linux user without rustup.
- `cp env_template env && source env` works after adding a test API key/model.
- `timem --help` matches README startup/config guidance.
- `timem --shell` starts, `/help` is intercepted by the shell UI, and `/exit` exits.
- `timem --no-open` prints a loopback URL and serves the embedded Web UI.
- `./uninstall.sh` removes installed commands without deleting user-managed env
  files or memory data.

## Live Model Service Smoke

Run only with explicit throwaway credentials. Do not add credentials or raw live
audit logs to git.

Acceptance:

- One normal XML response completes without protocol repair.
- One run_bash action completes and renders as a tool event.
- One malformed fixture or naturally malformed response enters protocol repair
  and recovers, or produces a bounded user-visible failure after the configured
  repair limit.
- Model usage fields update input/output/cache telemetry.
- API audit redacts keys and does not store private prompt text outside the
  intended audit files.

## Evidence Rules

- CI remains authoritative for deterministic checks.
- Manual smoke is evidence for host-specific behavior only; do not use it to
  waive failing unit, integration, Web, or script checks.
- If a manual row fails, either fix it before release or explicitly document the
  unsupported environment and the reason.

## Recent Local Evidence

| Date | Commit | Host | Scope | Result |
|---|---|---|---|---|
| 2026-09-15 | working tree | macOS Darwin 26.6.2 arm64, real Chrome | Full `tests/browser/stream-preview-suite.mjs` on the production bundle: 23 scenarios including multi-round DOM stability, provisional UI, work collapse/round continuity, and real Host + HTTP SSE + Chrome across xml/json/native protocols, non-stream variants, Stop with partial output, and supplements. Plus reduce-motion determinism evidence. | Passed: all 23 scenarios green. The two origin/main macOS CI failures were reproduced locally by emulating the host `prefers-reduced-motion: reduce` at the failing assertion, then eliminated by pinning the suite to `no-preference` at startup and after every reduced-motion scenario; an adversarial host-reduce injection ahead of the pin stayed green. |
| 2026-07-16 | `fd6ac7f` | macOS Darwin 25.5.0 arm64, Codex in-app Chromium browser | Fake-model-server Web smoke on `timem --no-open`: initial desktop layout, task submit, rapid repeated Stop/Send during an active turn, second turn completion, console error check, 390px mobile viewport composer/overflow check. | Passed: no horizontal overflow, composer stayed visible, session state returned from busy to ready, no `active_turn_not_found`/runtime-error text, no browser console errors. |
| 2026-07-17 | working tree | macOS Darwin 25.5.0 arm64, Codex in-app Chromium browser, Aliyun XML model service | Manual ToolGen live-model-service smoke: complete a tool-using task, invoke ToolGen from that task's completion row, provide optional guidance, run the same Session/Context turn, self-test and publish one Session tool, then inspect it through ToolRepo. | Passed: the source final answer remained visible; one semantically named tool was published after runtime validation; the composer control count changed from 0 to 1; ToolRepo rendered its tree, synopsis, README, and source; desktop and 390px mobile layouts had no overlap or horizontal overflow. Three genuinely malformed model responses (non-array action payload, invalid JSON, and malformed CDATA closing) were repaired successfully and retained as protocol-robustness evidence. No credential, raw audit payload, or local Session identifier is recorded here. |
| 2026-07-20 | working tree | macOS Darwin 25.5.0 arm64, Codex in-app Chromium browser | Responsive layout smoke at 1280px, 768px, 390px, and 320px, including shell width, composer width, header width, document overflow, and mobile sidebar transform/visibility. | Passed: each viewport had no horizontal overflow; the app shell matched the viewport width; the composer remained inside the shell; at 320px the sidebar stayed hidden off-canvas until explicitly opened. |
| 2026-07-21 | `df659df` | macOS Darwin 25.5.0 arm64, release shell binary under `expect` pseudo-TTY | `scripts/real_tty_smoke.expect`: startup, `/help`, `/prof`, bracketed multiline paste, edited paste recovery with return-to-edit/cancel, `/config` protocol switch and invalid custom endpoint rejection, `/workspace` cancel, `/exit`. | Passed: shell commands were intercepted locally without model calls; paste placeholders rendered in reverse video; recovery prompts accepted Ctrl+C/Esc/return-to-edit paths; no duplicate prompt row or stuck input was detected by the smoke. |
| 2026-07-21 | `a897439` | macOS Darwin 25.5.0 arm64, Codex in-app Chromium browser, fake OpenAI-compatible model service | Rebuilt `timem-web` release binary, opened authenticated local Web UI, confirmed connected baseline, stopped the runtime process, then inspected the page with the Activity panel closed. | Passed: sidebar state changed to `Runtime exited. Restart timem-web.`, the main chat workspace rendered a visible `Runtime exited` banner with restart guidance, and the document had no horizontal overflow. |
| 2026-07-21 | working tree | macOS Darwin 25.5.0 arm64, Codex in-app Chromium browser, fake model server through OpenAI Responses wire protocol | Rebuilt `timem-web`, started `scripts/fake_openai_server.py`, opened authenticated Web UI, submitted one simple task, then stopped the Web host and inspected the still-open page. | Passed: default XML response completed without protocol repair, final answer and token telemetry rendered, composer stayed docked with no horizontal overflow, and after Web host shutdown the page showed `Runtime exited` plus restart guidance while disabling the composer. |
| 2026-07-21 | `1.0` working tree | macOS Darwin 25.5.0 arm64, Codex in-app Chromium browser, fake OpenAI-compatible model service | Browser UX smoke on `timem --no-open`: authenticated startup, connected baseline, one user turn, final answer telemetry, desktop overflow check, 390px mobile overflow/composer check, then Web host shutdown while the page stayed open. | Passed: Session0, cwd, mem, and `Runtime connected` rendered; final answer and token telemetry appeared; desktop and 390px views had no horizontal overflow; composer stayed visible and enabled while runtime was connected; after shutdown, the page showed `Runtime exited` / `Restart timem-web` and disabled the composer. |
| 2026-08-14 | `00f50e6` / `v1.1.0` | macOS arm64, Codex in-app Chromium browser, isolated temporary data root | Timem Web release review: authenticated keyless startup, desktop 1280px and mobile 390x844 layout, selected-Session model settings opened from the model name, API key/model/protocol/Base URL controls, Escape close/focus restoration, context indicator placement, composer bounds, and browser console inspection. | Passed: no horizontal overflow at either viewport, settings remained fully reachable, model label used the intended compact typography, context usage stayed adjacent, Escape restored focus, composer remained in bounds, and the console contained no warning or error. |
| 2026-08-14 | `v1.1.2` | Ubuntu 22.04 x86_64 Host (address redacted), macOS in-app Chromium client | Cross-machine `timem-web --public` smoke from the published tag: unauthenticated/invalid-token HTTP, authenticated page and asset fetch, HttpOnly cookie reopen, two simultaneous browser tabs, WebSocket connected state, Session-scoped runtime setting apply/restore, graceful Host stop, locked disconnected UI, same-data/same-port restart, and token rotation. | Passed: the Host listened on `0.0.0.0`; missing/invalid credentials returned 401; authenticated HTTP, assets, health, and UI loaded; both reopened tabs reached `Runtime connected`; remote Session configuration was acknowledged and restored; stopped pages disabled mutation controls with restart guidance; the restarted Host restored Session0/CWD, rejected the old token, and accepted only the new URL. |
| 2026-08-15 | `31e06ea` / v1.1.3 candidate | macOS arm64, release `timem-web`, Codex in-app Chromium browser | Authenticated local startup and browser-tab identity smoke against the embedded production bundle. | Passed: the document title was `Timem`; the favicon and visible sidebar brand both resolved to `/timem_logo.png`; the PNG loaded at its expected 1236×1228 dimensions; the browser console contained no warning or error. |

Rows not covered by this local smoke remain explicit manual release work:
Safari, Firefox, iTerm2, Terminal.app, tmux, SSH, clean-machine install, and
live-model-service behavior with throwaway credentials.
