# Development and Validation

Coming from outside the repository? Start with the
[Contributor Agent guide](contributor-agent-guide.md). To install and use the
product rather than build it, see [Install and configuration](install-and-configuration.md).

## Before editing

1. Read [`AGENTS.md`](../AGENTS.md).
2. Read the affected directory's `module_boundary.md`.
3. Check [Architecture](architecture.md) and
   [Semantic project layout](semantic-project-layout.md) when ownership or
   dependencies may change.
4. Identify compatibility requirements for CLI, persisted data, and wire contracts.

Use stable Rust at or above the minimum declared in [`applications/timem/Cargo.toml`](../applications/timem/Cargo.toml).
For Web changes use the Node.js version from [CI](../.github/workflows/ci.yml)
and the pnpm version pinned in [`interfaces/web/package.json`](../interfaces/web/package.json).
Install frontend dependencies with:

```bash
pnpm --dir interfaces/web install --frozen-lockfile
```

## Run an isolated local Host

From the repository root, on macOS or Linux:

```bash
mem=$(mktemp -d)
cargo run --locked -p timem -- --no-open --space "$mem"
```

Open the loopback URL printed by the Host. The tracked Web bundle is embedded,
so no Node.js install or model credentials are needed just to open the local UI.
Stop the Host with `Ctrl+C` and remove the temporary directory if you no longer
need its data. For frontend source changes, rebuild the bundle before rerunning
the Host. Use [focused validation](#focused-validation) for the owning layer.

## Focused validation

Rust formatting and compilation:

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
```

Architecture and contract checks:

```bash
python3 scripts/architecture_guard.py --self-test
scripts/module_boundary_check.sh
scripts/test_contract_check.sh
```

Rust tests:

```bash
cargo test --workspace --locked -- --test-threads=1
```

Web tests and tracked production assets:

```bash
pnpm --dir interfaces/web test
pnpm --dir interfaces/web build
git diff --exit-code -- interfaces/web/dist
```

Performance-sensitive changes:

```bash
scripts/performance_guard.sh
```

Use the narrowest relevant checks while iterating, then run the complete gate
before delivery.

## Complete production gate

```bash
scripts/ci.sh
```

This is the authoritative local CI sequence. Do not report a change as fully
validated when an applicable step was skipped or failed; state the missing gate
and remaining risk explicitly.

## Change rules

- Fix the owning layer rather than copying semantics into a caller.
- Keep queues, retries, logs, event windows, and stores bounded.
- Preserve structured errors and fail closed for ownership, permission,
  destructive action, process identity, and unsupported targets.
- Update code, tests, contracts, architecture guards, and docs together when
  behavior changes.
- Web source changes must include the rebuilt `interfaces/web/dist` output and an
  explanation of generated differences.
- Do not commit secrets, private paths, user content, dependency directories,
  temporary diagnostics, or debug artifacts.
- Do not weaken or delete failing tests to manufacture a green result.

## Commits and release work

Keep commits scoped and inspect `git diff --check` plus `git status` before
committing. Pushing, tagging, publishing, and rewriting remote history require
explicit authorization. Release procedure and smoke checks are documented in
[Release management](release-management.md) and
[Manual release smoke checklist](manual-release-smoke.md).
