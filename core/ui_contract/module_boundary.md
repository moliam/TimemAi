# Core UI Contract Boundary

`core/ui_contract` owns UI-neutral data exchanged between Core, Bridges, and Interfaces.
It contains no presentation, transport, persistence, model execution, or Session orchestration.

For a wire shape change, start in [`src`](src) and its matching contract test;
`cargo test --locked -p timem_ui_contract --test projection_contract_tests` covers
Turn projections. Check the [Web binding](../../interfaces/web/src/protocol.ts)
as well: Rust round trips do not verify a TypeScript consumer.

## Current layout

- `SkillScope::Builtin` identifies product-provided documents independently of a user's directory or display name.
- `src/skills`: UI-neutral Session and default Skill actions, catalogs with a default selection revision and legacy inheritance status, one-shot apply and share counts, share targets and request replies. `ReloadPreview` and `ReloadApply` keep the current and previous version IDs distinct; the latter defaults to existing consumers in the current MEM and can select current Agent only. Inactive details expose eligibility and the count reply distinguishes loaded and inactive selections. No file access or policy.
- `src/preferences`: Interface-declared, UI-neutral startup preferences. Core maps these typed values to safe model instructions and to which Host-dependent builtins the model may see (`choice_support`); arbitrary prompt text is not part of the contract.
- `src/commands`: UI-neutral Session requests. It currently owns the ToolGen request contract.
- `src/projections`: authoritative UI-readable state shapes. It currently owns the Turn projection
  wire contract plus Session/Context/Worker identity, lifecycle, workspace, and aggregate activity
  shapes. Optional active-Turn `reasoning` identifies the request effort, endpoint and manual
  selection revision; finished projections never carry it. `reasoning.model_adjusted` is true
  only when a model adjustment changed this request's effective effort. False is omitted;
  absence on older projections means false. Clients must not infer this fact from a difference
  between displayed and saved levels. `waiting_model.rate_limited` is a
  Core-owned active-request fact: it is omitted when false, not endpoint catalog health.

`events` is added only when real types are extracted; empty architecture placeholders are forbidden.

## Rules

- This crate may depend only on data/serialization libraries needed by its public contracts.
- It must not depend on Agent, Session orchestration, platform, Bridge, or Interface crates.
- Contract serialization is stable and protected by tests under `core/ui_contract/tests`.
- Reducers, token allocation, lifecycle transitions, and use-case policy do not belong here.
- Rust package moves must preserve cross-language wire names unless a versioned protocol change is
  documented and tested.
