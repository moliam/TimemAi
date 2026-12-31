import { t } from "./i18n";
import type { TurnProjection } from "./protocol";
import { unconfiguredModelLabel } from "./model_service_ui";

export type ModelEndpoint = {
  id: string;
  name: string;
  model: string;
  api_protocol: string;
  response_protocol: string;
  base_url: string;
  max_llm_input_tokens: number;
  max_llm_output_tokens: number;
  stream: boolean;
  function_calling: boolean;
  api_key_configured: boolean;
  http_headers: Record<string, string>;
  request_fields: Record<string, unknown>;
  allow_cross_origin_redirects: boolean;
  private_ca_configured: boolean;
  requirements?: EndpointRequirements;
  catalog_id?: string | null;
  reasoning_effort?: string | null;
  native_compaction?: boolean;
  native_compaction_observation?: NativeCompactionObservation | null;
};

export type NativeCompactionObservation = {
  identity: string;
  supported: boolean;
  reason: string;
};

export type ModelEndpointDraft = {
  id?: string;
  name: string;
  model: string;
  api_protocol: string;
  response_protocol: string;
  base_url: string;
  max_llm_input_tokens: number;
  max_llm_output_tokens: number;
  stream: boolean;
  function_calling: boolean;
  api_key?: string;
  http_headers: Record<string, string>;
  request_fields: Record<string, unknown>;
  allow_cross_origin_redirects: boolean;
  private_ca_pem?: string;
  requirements?: EndpointRequirements;
  catalog_id?: string | null;
  reasoning_effort?: string | null;
  native_compaction?: boolean;
};

type ModelEndpointProfile = {
  model_endpoint_id?: string | null;
  model_endpoint_ids?: string[];
  model: string;
  api_protocol: string;
  response_protocol: string;
  base_url: string;
  max_llm_input_tokens: number;
  max_llm_output_tokens: number;
  stream: boolean;
  api_key_configured: boolean;
};

/** Upper bound mirrors the host-side MAX_MODEL_ENDPOINT_CHAIN guard. */
export const MAX_ENDPOINT_CHAIN_LENGTH = 20;

/** Adds an endpoint at the tail of the chain, or removes it when present. */
export function toggleEndpointInChain(
  chain: readonly string[],
  endpointId: string,
): string[] {
  return chain.includes(endpointId)
    ? chain.filter((id) => id !== endpointId)
    : [...chain, endpointId];
}

/** Moves a chain entry from one position to another; invalid moves no-op. */
export function moveEndpointInChain(
  chain: readonly string[],
  from: number,
  to: number,
): string[] {
  if (
    from === to ||
    from < 0 ||
    to < 0 ||
    from >= chain.length ||
    to >= chain.length
  ) {
    return [...chain];
  }
  const next = [...chain];
  const [moved] = next.splice(from, 1);
  next.splice(to, 0, moved);
  return next;
}

export const MODEL_CONTEXT_WINDOW_OPTIONS = [
  100_000, 200_000, 300_000, 1_000_000,
] as const;
/** Maps the current total window to the unified select value.
 *
 * A user who explicitly chose "custom" keeps that mode even when the value
 * happens to equal a preset or the model's documented window; otherwise the
 * semantic option wins. This is what makes the custom number field reachable
 * from a preset value instead of silently snapping back to the preset. */
export function contextWindowSelectionMode(
  total: number,
  modelWindow: number | undefined,
  customRequested: boolean,
): string {
  if (customRequested) return "custom";
  if (modelWindow !== undefined && total === modelWindow) return "model";
  return MODEL_CONTEXT_WINDOW_OPTIONS.some((option) => option === total)
    ? String(total)
    : "custom";
}

export const MODEL_OUTPUT_TOKEN_OPTIONS = [10_000, 20_000, 50_000] as const;

export const REASONING_EFFORT_OPTIONS = [
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
] as const;

/// Sentinel value: turn thinking off. Core translates it per API protocol
/// (`thinking={"type":"disabled"}` for OpenAI-compatible, `reasoning.effort=none`
/// for responses).
export const REASONING_EFFORT_DISABLED = "disabled" as const;

// Mirrors the Core-side u32 token-count bound (config_edit::parse_token_count).
export const MAX_LLM_INPUT_TOKENS_CEILING = 4_294_967_295;

export function isValidMaxLlmInputTokens(value: number): boolean {
  return (
    Number.isInteger(value) && value >= 1 && value <= MAX_LLM_INPUT_TOKENS_CEILING
  );
}

export function formatContextWindowTokens(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens < 1_000) return String(tokens);
  if (tokens % 1_000_000 === 0) return `${tokens / 1_000_000}M`;
  return `${tokens / 1_000}K`;
}

/// Compact protocol label for endpoint buttons: openai-comp / openai-resp /
/// anthropic; unknown values fall back to the raw string.
export function apiProtocolShort(protocol: string): string {
  switch (protocol) {
    case "openai-compatible":
      return "openai-comp";
    case "openai-responses":
      return "openai-resp";
    case "anthropic":
      return "anthropic";
    default:
      return protocol;
  }
}

export function endpointMatchesEffectiveProfile(
  endpoint: ModelEndpoint,
  profile: ModelEndpointProfile | undefined,
): boolean {
  return (
    !!profile &&
    endpoint.model === profile.model &&
    endpoint.api_protocol === profile.api_protocol &&
    endpoint.response_protocol === profile.response_protocol &&
    endpoint.base_url === profile.base_url &&
    endpoint.max_llm_input_tokens === profile.max_llm_input_tokens &&
    endpoint.max_llm_output_tokens === profile.max_llm_output_tokens &&
    endpoint.stream === profile.stream &&
    endpoint.api_key_configured === profile.api_key_configured
  );
}

export function endpointMatchesProfileShape(
  endpoint: ModelEndpoint,
  profile: ModelEndpointProfile | undefined,
): boolean {
  return (
    !!profile &&
    endpoint.model === profile.model &&
    endpoint.api_protocol === profile.api_protocol &&
    endpoint.response_protocol === profile.response_protocol &&
    endpoint.base_url === profile.base_url &&
    endpoint.max_llm_output_tokens === profile.max_llm_output_tokens &&
    endpoint.stream === profile.stream &&
    endpoint.api_key_configured === profile.api_key_configured
  );
}

export function endpointMatchesProfile(
  endpoint: ModelEndpoint,
  profile: ModelEndpointProfile | undefined,
): boolean {
  if (profile?.model_endpoint_id) return endpoint.id === profile.model_endpoint_id;
  return endpointMatchesEffectiveProfile(endpoint, profile);
}

export function endpointNameForProfile(
  endpoints: readonly ModelEndpoint[],
  profile: ModelEndpointProfile | undefined,
): string | undefined {
  return endpoints.find((endpoint) => endpointMatchesProfile(endpoint, profile))
    ?.name;
}

// A saved preset match is a display name, not proof that a Session has a route.
// Render the Host-provided profile without changing selection or admission.
export function endpointLabelForProfile(
  endpoints: readonly ModelEndpoint[],
  profile: ModelEndpointProfile | undefined,
): string {
  if (profile?.model_endpoint_id) {
    return endpoints.find((endpoint) => endpoint.id === profile.model_endpoint_id)?.name
      ?? t("modelService.endpointDeleted");
  }
  if (!profile?.model.trim()) return unconfiguredModelLabel();
  return endpointNameForProfile(endpoints, profile)
    ?? t("modelService.customConfig", { model: profile.model.trim() });
}

export function endpointDraftValid(draft: ModelEndpointDraft): boolean {
  return (
    !!draft.name.trim() &&
    !!draft.model.trim() &&
    !!draft.api_protocol.trim() &&
    !!draft.response_protocol.trim() &&
    !!draft.base_url.trim() &&
    Object.keys(draft.http_headers ?? {}).every((name) => !!name.trim()) &&
    Object.keys(draft.request_fields ?? {}).every((name) => !!name.trim()) &&
    isValidMaxLlmInputTokens(draft.max_llm_input_tokens) &&
    Number.isInteger(draft.max_llm_output_tokens) &&
    draft.max_llm_output_tokens >= 512 && draft.max_llm_output_tokens <= MAX_LLM_INPUT_TOKENS_CEILING
  );
}

function canonicalEndpointValue(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(canonicalEndpointValue);
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value as Record<string, unknown>)
        .filter(([, item]) => item !== undefined)
        .sort(([left], [right]) => left.localeCompare(right))
        .map(([key, item]) => [key, canonicalEndpointValue(item)]),
    );
  }
  return value;
}

function comparableEndpointDraft(draft: ModelEndpointDraft): unknown {
  const requirements = draft.requirements;
  return canonicalEndpointValue({
    id: draft.id ?? null,
    catalog_id: draft.catalog_id ?? null,
    name: draft.name,
    model: draft.model,
    api_protocol: draft.api_protocol,
    response_protocol: draft.response_protocol,
    base_url: draft.base_url,
    max_llm_input_tokens: draft.max_llm_input_tokens,
    max_llm_output_tokens: draft.max_llm_output_tokens,
    stream: draft.stream,
    function_calling: draft.function_calling,
    native_compaction: nativeCompactionEnabled(draft),
    api_key: draft.api_key ?? null,
    http_headers: draft.http_headers ?? {},
    request_fields: draft.request_fields ?? {},
    allow_cross_origin_redirects: draft.allow_cross_origin_redirects,
    private_ca_pem: draft.private_ca_pem ?? null,
    reasoning_effort: draft.reasoning_effort ?? null,
    requirements: requirements ? {
      version: requirements.version,
      provider: requirements.provider ?? null,
      allowed_reasoning: requirements.allowed_reasoning == null
        ? null
        : [...new Set(requirements.allowed_reasoning)],
      adaptive_reasoning: requirements.adaptive_reasoning ?? null,
      wire: requirements.wire ?? null,
      field_sources: requirements.field_sources,
    } : null,
  });
}

export function endpointDraftChanged(
  initial: ModelEndpointDraft,
  current: ModelEndpointDraft,
): boolean {
  return JSON.stringify(comparableEndpointDraft(initial)) !== JSON.stringify(comparableEndpointDraft(current));
}

export type CatalogModel = {
  id: string; revision: number; provider: string; model: string; label: string; base_url: string;
  efforts: string[]; default_effort: string; middle_default: boolean;
  min_input: number; max_input: number; min_output: number; max_output: number;
  context_window: number;
  input_modalities?: string[];
  protocols: { protocol: string; base_url?: string; disabled_reason: string | null;
    function_calling: "supported" | "conditional" | "unsupported" | "unknown";
    reasoning_adapter?: string;
    required_tool_choice?: boolean;
    fixed_effort: string | null; fixed_reason: string | null }[];
};

// Documented image input support for the active route. Unknown modalities
// (older snapshots) stay permissive so the hint never blocks legitimate use.
export function catalogAcceptsImages(model: CatalogModel | undefined): boolean | undefined {
  if (!model?.input_modalities) return undefined;
  return model.input_modalities.includes("image");
}

// Resolve the catalog entry behind an endpoint. Catalog endpoints match by
// catalog_id; template endpoints (requirements.provider set) match by model id
// so hand-tuned copies of a preset still surface its documented facts.
// Mirror of the host-side image_media_type admission (png/jpg/jpeg/webp/gif):
// these extensions become vision input parts on send.
export function isImageFileName(name: string | undefined): boolean {
  return !!name && /\.(png|jpe?g|webp|gif)$/i.test(name);
}

// Mirrors the Core's `model_requirements::provider`: an explicit provider in
// the requirements wins for every version; only a legacy (v0) endpoint
// without one derives its provider from the preset id.
export function endpointProvider(
  endpoint: Pick<ModelEndpoint, "catalog_id" | "requirements">,
  catalog: readonly CatalogModel[],
): string | undefined {
  const requirements = endpoint.requirements;
  const explicit = requirements?.provider;
  if (explicit !== undefined && explicit !== null) return explicit;
  if (requirements && requirements.version > 0) return undefined;
  if (endpoint.catalog_id) {
    return catalog.find((model) => model.id === endpoint.catalog_id)?.provider;
  }
  return undefined;
}

// The catalog entry the Core will resolve for this endpoint, following the
// same provider source of truth. A miss is no catalog model — never a
// fallback to the preset id, which may name another model.
export function endpointCatalogModel(
  endpoint: Pick<ModelEndpoint, "catalog_id" | "model" | "requirements"> | undefined,
  catalog: readonly CatalogModel[],
): CatalogModel | undefined {
  if (!endpoint) return undefined;
  const provider = endpointProvider(endpoint, catalog);
  if (provider === undefined) return undefined;
  return catalog.find(
    (model) => model.provider === provider && model.model === endpoint.model,
  );
}

// The preset id names one model under one provider. When the model id or the
// provider changes (requirements v1), the id is dropped with the edit, exactly
// as the Host drops it on save. A legacy (v0) endpoint keeps its id: there it
// is the only identity and the Host validates the pair strictly. An explicit
// `catalog_id` in the same patch (template selection) is applied by the caller.
function dropStaleCatalogId(
  draft: Pick<ModelEndpointDraft, "catalog_id" | "model" | "requirements">,
  requirements: EndpointRequirements,
  model: string,
): string | null | undefined {
  if ((requirements.version ?? 0) <= 0) return draft.catalog_id;
  const before = endpointProvider({ ...draft, catalog_id: undefined }, []);
  const after = requirements.provider ?? undefined;
  if (before !== after || model !== draft.model) return null;
  return draft.catalog_id;
}


export function endpointReasoningCandidates(catalogLevels?: readonly string[], declared?: readonly string[] | null): readonly string[] {
  return catalogLevels ?? [...new Set(["none", ...REASONING_EFFORT_OPTIONS, ...(declared ?? [])])];
}

export type EndpointWire = Record<string, unknown>;

export function parseEndpointWire(text: string): { value: EndpointWire | null; valid: boolean } {
  if (!text.trim()) return { value: null, valid: true };
  if (new TextEncoder().encode(text).length > 8192) return { value: null, valid: false };
  try {
    const value: unknown = JSON.parse(text);
    if (value !== null && typeof value === "object" && !Array.isArray(value)) {
      return { value: value as EndpointWire, valid: true };
    }
  } catch { /* keep invalid JSON in the draft */ }
  return { value: null, valid: false };
}

export type EndpointRequirements = {
  version: number;
  provider?: string | null;
  allowed_reasoning?: string[] | null;
  adaptive_reasoning?: boolean | null;
  field_sources: Record<string, "template" | "user">;
  wire?: EndpointWire | null;
};

export function effectiveAllowedReasoning(
  allowed: readonly string[] | null | undefined,
  modelEfforts: readonly string[] | undefined,
  daily: string | null | undefined,
): string[] {
  return [...new Set(allowed ?? modelEfforts ?? (daily ? [daily] : []))];
}

type ReasoningEndpoint = Pick<ModelEndpoint, "api_protocol" | "reasoning_effort" | "catalog_id" | "model" | "requirements">;
type ReasoningProfile = {
  active_model_endpoint_id?: string | null;
  model_endpoint_id?: string | null;
  endpoint_reasoning_efforts?: Record<string, string>;
  reasoning_effort_override?: string | null;
  reasoning_effort?: string | null;
};

function displayEffort(effort?: string | null): string {
  return effort === REASONING_EFFORT_DISABLED ? "none" : effort ?? "";
}

// A saved value alone is not evidence of selectable capabilities. A protocol
// can further restrict the model (e.g. Chat fixed to none, Responses not fixed).
export function sessionReasoningOptions(
  endpoint: ReasoningEndpoint | undefined,
  catalog: readonly CatalogModel[],
): string[] {
  if (!endpoint || endpoint.api_protocol === "anthropic") return [];
  const model = endpointCatalogModel(endpoint, catalog);
  const protocol = model?.protocols.find((item) => item.protocol === endpoint.api_protocol);
  // Older snapshots may have no protocol descriptors at all. Once present,
  // a missing or disabled protocol cannot borrow another adapter's choices.
  if ((model?.protocols.length && !protocol) || protocol?.disabled_reason != null) return [];
  const fixed = displayEffort(protocol?.fixed_effort);
  const levels = endpoint.requirements?.allowed_reasoning ?? model?.efforts ?? [];
  return [...new Set(levels.map(displayEffort))].filter((level) =>
    level && (!fixed || level === fixed) && (!model || model.efforts.includes(level)),
  );
}

export function sharedReasoningLevel(
  endpoint: ReasoningEndpoint | undefined,
  catalog: readonly CatalogModel[],
  options = sessionReasoningOptions(endpoint, catalog),
): string {
  if (!endpoint || endpoint.api_protocol === "anthropic") return "";
  const model = endpointCatalogModel(endpoint, catalog);
  const configured = displayEffort(endpoint.reasoning_effort);
  if (options.includes(configured) || (!model && endpoint.requirements?.allowed_reasoning == null)) {
    return configured;
  }
  // Legacy requirements never inject the catalog default into a request.
  const fallback = displayEffort(model?.default_effort);
  return (endpoint.requirements?.version ?? 0) > 0 && options.includes(fallback) ? fallback : "";
}

// The picker edits a preference, not its current effect. In particular a
// matching default can be pinned, and an invalid pin can still be cleared.
export function endpointReasoningChoice(
  profile: ReasoningProfile | undefined,
  endpoint: ReasoningEndpoint & { id: string },
  catalog: readonly CatalogModel[],
) {
  const options = sessionReasoningOptions(endpoint, catalog);
  const shared = sharedReasoningLevel(endpoint, catalog, options);
  const overrides = profile?.endpoint_reasoning_efforts;
  const value = displayEffort(overrides && Object.hasOwn(overrides, endpoint.id) ? overrides[endpoint.id] : undefined);
  const legacy = displayEffort(profile?.reasoning_effort_override);
  const followsAgent = options.includes(legacy);
  const inherited = followsAgent ? legacy : shared;
  const active = profile?.active_model_endpoint_id ?? profile?.model_endpoint_id;
  const projected = active === endpoint.id ? displayEffort(profile?.reasoning_effort) : "";
  const effective = options.includes(projected) ? projected : options.includes(value) ? value : inherited;
  const source = value ? (options.includes(value) ? "fixed" : "invalid") : followsAgent ? "legacy" : "default";
  return { options, shared, inherited, followsAgent, value, effective, source };
}

// Header only. A legacy profile without route IDs can describe the runtime
// itself, never an identified row of the Agent's chain.
export function savedReasoningLevel(
  profile: ReasoningProfile | undefined,
  endpointId: string | null | undefined,
  endpoint: ReasoningEndpoint | undefined,
  catalog: readonly CatalogModel[],
): string {
  const activeId = profile?.active_model_endpoint_id ?? profile?.model_endpoint_id;
  if (endpoint && endpointId && activeId) {
    return endpointReasoningChoice(profile, { ...endpoint, id: endpointId }, catalog).effective;
  }
  return displayEffort(profile?.reasoning_effort ??
    (endpointId ? profile?.endpoint_reasoning_efforts?.[endpointId] : undefined) ??
    sharedReasoningLevel(endpoint, catalog));
}

// Resolve both label and tint together: neither an ineligible request nor a
// fallback label can inherit a model-adjustment marker from another selection.
export function headerReasoning(
  projection: TurnProjection | undefined,
  endpointId: string | null | undefined,
  selectionRevision: number | undefined,
  saved: string,
  options: readonly string[],
  defaultEffort: string,
): { value: string; transient: boolean } {
  const live = projection?.state === "active" ? projection.reasoning : undefined;
  const effort = displayEffort(live?.effort);
  if (
    live && endpointId && live.endpoint_id === endpointId &&
    selectionRevision !== undefined && live.selection_revision === selectionRevision &&
    (options.includes(effort) || effort === "none" || (!options.length && effort === saved))
  ) {
    // A legacy request may disable reasoning outside the selectable levels.
    return { value: effort, transient: options.includes(effort) && live.model_adjusted === true };
  }
  const value = !options.length || options.includes(saved) ? saved
    : options.includes(defaultEffort) ? defaultEffort : "";
  return { value, transient: false };
}

export function endpointInputWindow(
  endpoint: Pick<ModelEndpoint, "id" | "max_llm_input_tokens" | "max_llm_output_tokens" | "model" | "catalog_id" | "requirements">,
  catalog: readonly CatalogModel[],
  profile?: {
    active_model_endpoint_id?: string | null;
    model_endpoint_id?: string | null;
    max_llm_input_tokens: number;
    endpoint_max_input_tokens?: Record<string, number>;
  },
) {
  const model = endpointCatalogModel(endpoint, catalog);
  const min = model?.min_input ?? 1;
  const max = model ? Math.min(model.max_input, model.context_window - endpoint.max_llm_output_tokens)
    : MAX_LLM_INPUT_TOKENS_CEILING;
  const overrides = profile?.endpoint_max_input_tokens;
  const override = overrides && Object.hasOwn(overrides, endpoint.id) ? overrides[endpoint.id] : undefined;
  const active = profile?.active_model_endpoint_id ?? profile?.model_endpoint_id;
  const valid = override !== undefined && isValidMaxLlmInputTokens(override) && override >= min && override <= max;
  const effective = profile && endpoint.id === active ? profile.max_llm_input_tokens
    : valid ? override : endpoint.max_llm_input_tokens;
  return { min, max, override, effective, invalid: override !== undefined && !valid };
}

// A blur is not an edit. Clearing an existing preference restores the shared
// cap, even if a catalog change made that preference ineligible.
export function endpointInputChange(raw: string, window: ReturnType<typeof endpointInputWindow>): number | null | undefined {
  if (!raw.trim()) return window.override === undefined ? undefined : null;
  const value = Number(raw);
  return isValidMaxLlmInputTokens(value) && value >= window.min && value <= window.max && value !== window.effective
    ? value : undefined;
}

const CUSTOM_REASONING_LEVEL_ORDER = ["none", ...REASONING_EFFORT_OPTIONS] as const;

function orderReasoningLevels(
  levels: readonly string[],
  modelEfforts: readonly string[] | undefined,
): string[] {
  const order = modelEfforts ?? CUSTOM_REASONING_LEVEL_ORDER;
  const rank = new Map(order.map((level, index) => [level, index]));
  const unique = [...new Set(levels)];
  // Unknown custom levels carry user-declared ordering semantics. Do not guess
  // their rank or move them relative to recognized levels.
  if (unique.some((level) => !rank.has(level))) return unique;
  return unique
    .map((level, index) => ({ level, index, rank: rank.get(level) }))
    .sort((left, right) =>
      left.rank !== undefined && right.rank !== undefined
        ? left.rank - right.rank
        : left.rank !== undefined
          ? -1
          : right.rank !== undefined
            ? 1
            : left.index - right.index,
    )
    .map(({ level }) => level);
}

export function toggleAllowedReasoning(
  allowed: readonly string[] | null | undefined,
  modelEfforts: readonly string[] | undefined,
  daily: string | null | undefined,
  defaultEffort: string | null | undefined,
  level: string,
  checked: boolean,
): { allowedReasoning: string[]; dailyReasoning: string } {
  const current = effectiveAllowedReasoning(allowed, modelEfforts, daily);
  const changed = checked
    ? [...new Set([...current, level])]
    : current.filter((value) => value !== level);
  const retained = changed.length > 0 ? changed : current.length > 0 ? current : [level];
  const next = orderReasoningLevels(retained, modelEfforts);
  const dailyReasoning = daily && next.includes(daily)
    ? daily
    : defaultEffort && next.includes(defaultEffort)
      ? defaultEffort
      : next[0];
  return { allowedReasoning: next, dailyReasoning };
}

export type EndpointCapabilityIssue =
  | { code: "daily_not_allowed" }
  | { code: "model_capabilities_missing" }
  | { code: "provider_protocol_unsupported" }
  | { code: "protocol_unsupported" }
  | { code: "fixed_reasoning"; level: string }
  | { code: "daily_reasoning_unsupported" }
  | { code: "allowed_reasoning_unsupported" }
  | { code: "input_budget" }
  | { code: "output_budget" };

export type ProviderSpec = {
  id: string;
  allowed_protocols: string[];
  requires_catalog: boolean;
};

// An empty choice is not the same as explicitly pinning the catalog value.
// Legacy requests do not inherit a catalog H0, even with a known preset.
export function editorDailyDefault(draft: ModelEndpointDraft, model?: CatalogModel): string | null {
  return draft.requirements?.version === 1 ? model?.default_effort ?? null : null;
}

export function endpointCapabilityIssue(
  draft: ModelEndpointDraft,
  model: CatalogModel | undefined,
  providers: ProviderSpec[] = [],
  mode: "create" | "edit" = "edit",
): EndpointCapabilityIssue | null {
  const allowed = draft.requirements?.allowed_reasoning;
  const daily = draft.reasoning_effort === REASONING_EFFORT_DISABLED
    ? "none"
    : draft.reasoning_effort ?? (mode === "edit" ? editorDailyDefault(draft, model) : null);
  if (allowed != null && (!allowed.length || (daily != null && !allowed.includes(daily))))
    return { code: "daily_not_allowed" };
  const spec = providers.find((candidate) => candidate.id === draft.requirements?.provider);
  // Provider admission is table-driven from the catalog projection; per-model
  // protocol admission is decided by the catalog profiles below.
  if (spec?.requires_catalog && !model) return { code: "model_capabilities_missing" };
  if (spec && !spec.allowed_protocols.includes(draft.api_protocol))
    return { code: "provider_protocol_unsupported" };
  if (!model) return null;
  const protocol = model.protocols.find((item) => item.protocol === draft.api_protocol);
  if (!protocol || protocol.disabled_reason) return { code: "protocol_unsupported" };
  if (protocol.fixed_effort != null && daily !== protocol.fixed_effort)
    return { code: "fixed_reasoning", level: protocol.fixed_effort };
  if (daily != null && !model.efforts.includes(daily))
    return { code: "daily_reasoning_unsupported" };
  if (allowed != null && allowed.some((level) => !model.efforts.includes(level)))
    return { code: "allowed_reasoning_unsupported" };
  if (draft.max_llm_input_tokens < model.min_input || draft.max_llm_input_tokens > model.max_input)
    return { code: "input_budget" };
  if (draft.max_llm_output_tokens < model.min_output || draft.max_llm_output_tokens > model.max_output)
    return { code: "output_budget" };
  return null;
}

export function endpointCapabilityIssueMessage(issue: EndpointCapabilityIssue): string {
  switch (issue.code) {
    case "daily_not_allowed": return t("endpoints.validationDailyNotAllowed");
    case "model_capabilities_missing": return t("endpoints.validationCapabilitiesMissing");
    case "provider_protocol_unsupported": return t("endpoints.validationProviderProtocol");
    case "protocol_unsupported": return t("endpoints.validationProtocolUnsupported");
    case "fixed_reasoning": return t("endpoints.validationFixedReasoning", { level: issue.level });
    case "daily_reasoning_unsupported": return t("endpoints.validationDailyUnsupported");
    case "allowed_reasoning_unsupported": return t("endpoints.validationAllowedUnsupported");
    case "input_budget": return t("endpoints.validationInputBudget");
    case "output_budget": return t("endpoints.validationOutputBudget");
  }
}

/** Applies a unified context-window choice: the output budget stays and the
 * input budget takes the remainder (clamped to a positive integer). */
export function applyContextWindowChoice(
  draft: ModelEndpointDraft,
  windowTokens: number,
): ModelEndpointDraft {
  const output = Math.max(0, Math.floor(draft.max_llm_output_tokens));
  const input = Math.max(1, Math.floor(windowTokens) - output);
  return { ...draft, max_llm_input_tokens: input };
}

export type EndpointContextWindowWarning = { total: number; known: number };

/** Warning-only mismatch between the configured window (input + output) and
 * the model's documented context window. An oversized choice never blocks
 * saving: the host compresses at the model's real window. */
export function endpointContextWindowWarning(
  budget: Pick<ModelEndpointDraft, "max_llm_input_tokens" | "max_llm_output_tokens">,
  model: CatalogModel | undefined,
): EndpointContextWindowWarning | null {
  if (!model) return null;
  const total = budget.max_llm_input_tokens + budget.max_llm_output_tokens;
  return total > model.context_window ? { total, known: model.context_window } : null;
}

export function endpointImportIssueMessage(issue: string): string {
  const code = issue.split(":", 1)[0];
  switch (code) {
    case "claude_effort_level_not_imported": return t("endpoints.importIssueClaudeEffortSkipped");
    case "claude_thinking_tokens_not_imported": return t("endpoints.importIssueClaudeThinkingSkipped");
    case "claude_thinking_tokens_invalid": return t("endpoints.importIssueClaudeThinkingInvalid");
    case "codex_ept_auth_token_missing": return t("endpoints.importIssueApiKeyMissing");
    case "claude_model_missing":
    case "codex_default_model_missing":
    case "codex_profile_model_missing":
    case "codex_profile_overlay_model_missing":
    case "codex_provider_model_missing":
      return t("endpoints.importIssueModelMissing");
    case "claude_settings_missing": return t("endpoints.importIssueClaudeSettingsMissing");
    case "codex_model_providers_missing": return t("endpoints.importIssueCodexProvidersMissing");
    case "codex_provider_base_url_missing": return t("endpoints.importIssueBaseUrlMissing");
    case "codex_provider_wire_api_unsupported": return t("endpoints.importIssueProtocolUnsupported");
    case "model_endpoint_import_candidate_limit":
    case "codex_profile_overlay_limit":
      return t("endpoints.importIssueLimitReached");
    case "claude_settings_read_failed":
    case "claude_settings_invalid":
    case "codex_config_read_failed":
    case "codex_config_invalid":
    case "codex_ept_auth_read_failed":
    case "codex_ept_auth_invalid":
    case "codex_profile_overlay_read_failed":
    case "codex_profile_overlay_invalid":
      return t("endpoints.importIssueConfigUnreadable");
    default: return t("endpoints.importIssueUnknown");
  }
}

export function endpointImportCommandErrorMessage(
  operation: "scan" | "apply",
  error: string | undefined,
): string {
  const code = error?.split(":", 1)[0] ?? "";
  if (operation === "scan") {
    if (code === "model_endpoint_import_directory_required"
      || code === "model_endpoint_import_directory_empty")
      return t("errors.endpointImportDirectoryRequired");
    if (code === "model_endpoint_import_home_user_unsupported")
      return t("errors.endpointImportHomeUserUnsupported");
    if (code === "home_directory_unavailable")
      return t("errors.endpointImportHomeUnavailable");
    if (/disconnect|timeout|socket|connection/i.test(error ?? ""))
      return t("errors.checkConnection");
    return t("errors.endpointImportScanRetry");
  }
  if (code === "model_endpoint_import_selection_empty"
    || code === "model_endpoint_import_candidate_id_empty")
    return t("errors.endpointImportSelectionRequired");
  if (code === "model_endpoint_import_selection_too_large")
    return t("errors.endpointImportSelectionTooLarge");
  if (code === "model_endpoint_import_candidate_not_found")
    return t("errors.endpointImportCandidateExpired");
  if (code.startsWith("model_endpoint_store_"))
    return t("errors.endpointStorageFailed");
  if (/disconnect|timeout|socket|connection/i.test(error ?? ""))
    return t("errors.checkConnection");
  return t("errors.endpointImportApplyRetry");
}

export function endpointSaveErrorMessage(error: string | undefined): string {
  if (!error) return t("errors.endpointSaveRetry");
  if (error.startsWith("endpoint_wire_") || error === "model_requirements_too_large") return t("endpoints.wireRejected");
  if (error === "model_endpoint_name_conflict") return t("errors.endpointNameConflict");
  if (error.startsWith("empty_model endpoint name")) return t("errors.endpointNameRequired");
  if (error.startsWith("empty_model endpoint model")) return t("errors.endpointModelRequired");
  if (error.startsWith("empty_model endpoint base url")) return t("errors.endpointBaseUrlRequired");
  if (error.startsWith("invalid_model_endpoint_api_key")) return t("errors.endpointApiKeyInvalid");
  if (error.startsWith("invalid_model_endpoint_headers")) return t("errors.endpointHeadersInvalid");
  if (error.startsWith("invalid_model_endpoint_request_fields")) return t("errors.endpointRequestFieldsInvalid");
  if (error.startsWith("invalid_model_endpoint_private_ca")) return t("errors.endpointPrivateCaInvalid");
  if (error === "model_endpoint_stream_requires_openai_compatible") return t("errors.endpointStreamProtocol");
  if (error === "model_endpoint_reasoning_effort_requires_openai_protocol") return t("errors.endpointReasoningProtocol");
  if ([
    "daily_reasoning_not_in_allowed_set",
    "invalid_allowed_reasoning",
    "allowed_reasoning_exceeds_model_capability",
    "catalog_reasoning_not_supported",
  ].includes(error)) return t("errors.endpointReasoningInvalid");
  if ([
    "provider_protocol_adapter_not_implemented",
    "catalog_protocol_not_supported",
    "catalog_model_mismatch",
  ].includes(error)) return t("errors.endpointProtocolInvalid");
  if (error === "model_capabilities_not_declared" || error === "catalog_model_not_found")
    return t("errors.endpointCapabilitiesUnavailable");
  if (error === "catalog_token_budget_out_of_range"
    || error === "invalid_model_endpoint_max_input_tokens"
    || error === "invalid_model_endpoint_max_output_tokens")
    return t("errors.endpointTokenBudgetInvalid");
  if (error.startsWith("model_endpoint_store_")) return t("errors.endpointStorageFailed");
  if (/disconnect|timeout|socket|connection/i.test(error)) return t("errors.endpointConnectionInterrupted");
  return t("errors.endpointSaveRetry");
}

const suggestionFields = ["name", "model", "provider", "api_protocol", "base_url", "stream", "function_calling", "reasoning_effort", "allowed_reasoning", "adaptive_reasoning", "max_llm_input_tokens", "max_llm_output_tokens"];
export function initialEndpointRequirements(endpoint?: ModelEndpoint, catalog: readonly CatalogModel[] = []): EndpointRequirements {
  if (endpoint?.requirements?.version === 1) return structuredClone(endpoint.requirements);
  const legacyRequirements = endpoint?.requirements;
  const directFields = suggestionFields.filter((field) =>
    !["provider", "allowed_reasoning", "adaptive_reasoning"].includes(field),
  );
  const fieldSources = endpoint
    ? Object.fromEntries(directFields.map((field) => [field, "user" as const]))
    : {};
  for (const field of ["provider", "allowed_reasoning", "adaptive_reasoning"] as const) {
    if (legacyRequirements?.[field] != null) fieldSources[field] = "user";
  }
  return {
    // Keep legacy policy until an explicit change to the model or reasoning.
    version: endpoint ? 0 : 1,
    provider: legacyRequirements?.provider ?? catalog.find((model) => model.id === endpoint?.catalog_id)?.provider,
    allowed_reasoning: legacyRequirements?.allowed_reasoning,
    adaptive_reasoning: legacyRequirements?.adaptive_reasoning,
    field_sources: fieldSources,
  };
}

// The editor derives a provider and field ownership to preview legacy presets.
// These conveniences must not leak into unrelated saves of legacy endpoints.
export function editorPolicyDraft(draft: ModelEndpointDraft): ModelEndpointDraft {
  return draft.requirements?.version === 0
    ? { ...draft, requirements: { ...draft.requirements, version: 1 } }
    : draft;
}

export function editEndpoint(draft: ModelEndpointDraft, patch: Partial<ModelEndpointDraft>): ModelEndpointDraft {
  const requirements = patch.requirements ?? draft.requirements ?? initialEndpointRequirements();
  const catalog_id = patch.catalog_id ?? dropStaleCatalogId(draft, requirements, patch.model ?? draft.model);
  return { ...draft, catalog_id, ...patch, requirements: { ...requirements,
    field_sources: { ...requirements.field_sources, ...Object.fromEntries(Object.keys(patch).filter(k => suggestionFields.includes(k)).map(k => [k, "user" as const])) } } };
}

export function editEndpointRequirements(draft: ModelEndpointDraft, patch: Partial<EndpointRequirements>): ModelEndpointDraft {
  const requirements = { ...(draft.requirements ?? initialEndpointRequirements()), ...patch };
  const catalog_id = dropStaleCatalogId(draft, requirements, draft.model);
  return { ...draft, catalog_id, requirements: { ...requirements, field_sources: {
    ...requirements.field_sources, ...Object.fromEntries(Object.keys(patch).map(k => [k, "user" as const])),
  } } };
}

// An absent protocol is not a license to invent its address.
export function templateBaseUrl(model: CatalogModel | undefined, protocol: string): string | undefined {
  const profile = model?.protocols.find(p => p.protocol === protocol);
  return profile ? profile.base_url ?? model?.base_url : undefined;
}

/** Template-suggested token budgets: capped defaults shared by apply and restore. */
export function templateBudgetSuggestion(model: CatalogModel | undefined): { input: number; output: number } | undefined {
  if (!model) return undefined;
  // Reserve the model's minimum input before choosing the output suggestion,
  // then cap input by the remaining context. A displayed template must never
  // start in a state that the Host will reject as an impossible token budget.
  const output = Math.min(
    20_000,
    model.max_output,
    model.context_window - model.min_input,
  );
  return {
    input: Math.min(256_000, model.max_input, model.context_window - output),
    output,
  };
}

/** Restore one token-budget field to the template-suggested default. */
export function restoreEndpointTemplateBudget(
  draft: ModelEndpointDraft,
  model: CatalogModel | undefined,
  field: "max_llm_input_tokens" | "max_llm_output_tokens",
): ModelEndpointDraft {
  const budget = templateBudgetSuggestion(model);
  if (!budget) return draft;
  const requirements = draft.requirements ?? initialEndpointRequirements();
  return { ...draft, [field]: budget[field === "max_llm_input_tokens" ? "input" : "output"],
    requirements: { ...requirements, field_sources: { ...requirements.field_sources, [field]: "template" as const } } };
}

// Visibility is value-based, independent of who last edited the field.
export function canRestoreEndpointTemplateUrl(draft: ModelEndpointDraft, model?: CatalogModel): boolean {
  const defaultUrl = templateBaseUrl(model, draft.api_protocol);
  return defaultUrl !== undefined && draft.base_url !== defaultUrl;
}

export function restoreEndpointTemplateUrl(draft: ModelEndpointDraft, model?: CatalogModel): ModelEndpointDraft {
  const base_url = templateBaseUrl(model, draft.api_protocol);
  if (base_url === undefined) return draft;
  const requirements = draft.requirements ?? initialEndpointRequirements();
  return { ...draft, base_url, requirements: { ...requirements,
    field_sources: { ...requirements.field_sources, base_url: "template" } } };
}

export function capabilityModelForDraft(
  draft: Pick<ModelEndpointDraft, "catalog_id" | "model" | "requirements"> | undefined,
  catalog: readonly CatalogModel[],
): CatalogModel | undefined {
  // Same resolution as a saved endpoint (and as the Core): the editor preview
  // must show the facts the request will get, not the template's.
  return draft && endpointCatalogModel(draft, catalog);
}

// Creation only. The catalog's middle fallback is not an official default.
export function creationReasoning(model: CatalogModel | undefined, protocol: string) {
  const profile = model?.protocols.find(p => p.protocol === protocol && !p.disabled_reason);
  if (!model || !profile || protocol === "anthropic") return { levels: undefined, daily: null };
  const fixed = profile.fixed_effort;
  const levels = fixed ? [fixed] : model.efforts;
  const daily = fixed ?? (model.middle_default === false && levels.includes(model.default_effort)
    ? model.default_effort
    : levels.length === 1 && profile.reasoning_adapter ? levels[0] : null);
  return { levels, daily };
}

export function resetCreationReasoning(draft: ModelEndpointDraft, catalog: readonly CatalogModel[]): ModelEndpointDraft {
  const { levels, daily } = creationReasoning(capabilityModelForDraft(draft, catalog), draft.api_protocol);
  const requirements = { ...(draft.requirements ?? initialEndpointRequirements()) };
  const sources = { ...requirements.field_sources };
  for (const field of ["allowed_reasoning", "reasoning_effort", "adaptive_reasoning"]) delete sources[field];
  if (levels) sources.allowed_reasoning = "template";
  if (daily) sources.reasoning_effort = "template";
  return {
    ...draft, reasoning_effort: daily,
    requirements: { ...requirements, field_sources: sources, allowed_reasoning: levels?.slice(), adaptive_reasoning: undefined },
  };
}

export function restoreEndpointTemplateReasoning(
  draft: ModelEndpointDraft,
  model?: CatalogModel,
): ModelEndpointDraft {
  if (!model || draft.catalog_id !== model.id) return draft;
  const requirements = draft.requirements ?? initialEndpointRequirements();
  const currentDaily = draft.reasoning_effort === REASONING_EFFORT_DISABLED
    ? "none"
    : draft.reasoning_effort;
  const repairsDaily = currentDaily != null && !model.efforts.includes(currentDaily);
  return {
    ...draft,
    ...(repairsDaily ? { reasoning_effort: model.default_effort } : {}),
    requirements: {
      ...requirements,
      allowed_reasoning: [...model.efforts],
      field_sources: {
        ...requirements.field_sources,
        allowed_reasoning: "template",
        ...(repairsDaily ? { reasoning_effort: "template" as const } : {}),
      },
    },
  };
}

/** Support makes the switch available; only an explicit preference turns it on. */
export function nativeCompactionEnabled(endpoint?: Pick<ModelEndpointDraft, "native_compaction">): boolean {
  return endpoint?.native_compaction === true;
}

/** The UI offers native compaction only after the endpoint demonstrated it. */
export function nativeCompactionSupported(endpoint: ModelEndpoint | undefined): boolean {
  return endpoint?.api_protocol === "openai-responses"
    && endpoint.native_compaction_observation?.supported === true;
}

/**
 * Upsert payload that flips only the native compaction preference. The Host
 * keeps the stored key, headers, request fields and private CA when the
 * report's masked or absent values come back unchanged.
 */
export function toggleEndpointNativeCompaction(endpoint: ModelEndpoint, enabled: boolean): ModelEndpointDraft {
  return {
    id: endpoint.id,
    name: endpoint.name,
    model: endpoint.model,
    api_protocol: endpoint.api_protocol,
    response_protocol: endpoint.response_protocol,
    base_url: endpoint.base_url,
    max_llm_input_tokens: endpoint.max_llm_input_tokens,
    max_llm_output_tokens: endpoint.max_llm_output_tokens,
    stream: endpoint.stream,
    function_calling: endpoint.function_calling,
    native_compaction: enabled,
    http_headers: endpoint.http_headers,
    request_fields: endpoint.request_fields,
    allow_cross_origin_redirects: endpoint.allow_cross_origin_redirects,
    requirements: endpoint.requirements,
    catalog_id: endpoint.catalog_id,
    reasoning_effort: endpoint.reasoning_effort,
  };
}

export function functionCallingDefault(model: CatalogModel | undefined, protocol: string): boolean {
  if (protocol === "openai-responses") return true;
  return model?.protocols.find((profile) => profile.protocol === protocol)?.function_calling !== "unsupported";
}

export function changeEndpointProtocol(draft: ModelEndpointDraft, api_protocol: string, model?: CatalogModel): ModelEndpointDraft {
  let next = editEndpoint(draft, { api_protocol, stream: api_protocol !== "anthropic" });
  const followsTemplate = draft.catalog_id === model?.id
    && draft.requirements?.field_sources.function_calling !== "user";
  if (api_protocol === "openai-responses" || followsTemplate) {
    const requirements = next.requirements ?? initialEndpointRequirements();
    next = {
      ...next,
      function_calling: functionCallingDefault(model, api_protocol),
      requirements: {
        ...requirements,
        field_sources: {
          ...requirements.field_sources,
          function_calling: model ? "template" : requirements.field_sources.function_calling ?? "user",
        },
      },
    };
  }
  // Value-based, like canRestoreEndpointTemplateUrl: when the current address
  // equals any template entry of this model, switching protocols follows the
  // template; a custom proxy address stays untouched.
  const templateAddresses = model == null
    ? []
    : model.protocols.map((profile) => profile.base_url ?? model.base_url);
  const followsTemplateAddress = model != null
    && draft.catalog_id === model.id
    && templateAddresses.includes(draft.base_url.trim());
  return followsTemplateAddress ? restoreEndpointTemplateUrl(next, model) : next;
}

export function applyEndpointTemplate(draft: ModelEndpointDraft, model?: CatalogModel): ModelEndpointDraft {
  if (!model) return { ...draft, catalog_id: null };
  const protocol = model.protocols.find(p => !p.disabled_reason);
  if (!protocol) return draft;
  const requirements = structuredClone(draft.requirements ?? initialEndpointRequirements());
  // A user-owned address (custom proxy, migrated legacy value) survives a
  // template switch: applying a template keeps user-tuned legal inputs, and
  // the editor offers "restore default URL" separately. Template-owned or
  // absent values follow the template below.
  const next = { ...draft, catalog_id: model.id, requirements };
  const effectiveProtocol = requirements.field_sources.api_protocol === "user" ? draft.api_protocol : protocol.protocol;
  const base_url = templateBaseUrl(model, effectiveProtocol);
  const budget = templateBudgetSuggestion(model)!;
  const suggestions: Partial<ModelEndpointDraft> = {
    name: model.label, model: model.model, ...(base_url === undefined ? {} : { base_url }), api_protocol: protocol.protocol,
    stream: true, function_calling: functionCallingDefault(model, effectiveProtocol),
    reasoning_effort: protocol.fixed_effort ?? model.default_effort,
    max_llm_input_tokens: budget.input,
    max_llm_output_tokens: budget.output,
  };
  for (const [key, value] of Object.entries(suggestions)) {
    if (requirements.field_sources[key] !== "user") {
      Object.assign(next, { [key]: value }); requirements.field_sources[key] = "template";
    }
  }
  // This endpoint preference is not template-owned and must stay out of field_sources.
  next.native_compaction = nativeCompactionEnabled(draft);
  if (effectiveProtocol === "openai-responses") {
    next.function_calling = true;
    requirements.field_sources.function_calling = "template";
  }
  for (const [key, value] of Object.entries({ provider: model.provider, allowed_reasoning: model.efforts, adaptive_reasoning: model.default_effort !== "none" })) {
    if (requirements.field_sources[key] !== "user") {
      Object.assign(requirements, { [key]: value }); requirements.field_sources[key] = "template";
    }
  }
  const currentDaily = next.reasoning_effort === REASONING_EFFORT_DISABLED
    ? "none"
    : next.reasoning_effort;
  const templateDaily = protocol.fixed_effort ?? model.default_effort;
  if (currentDaily != null && !model.efforts.includes(currentDaily)) {
    next.reasoning_effort = templateDaily;
    requirements.field_sources.reasoning_effort = "template";
  }
  return next;
}

const endpointProtocols = ["openai-compatible", "openai-responses", "anthropic"];
export function endpointProtocolOptions(draft: ModelEndpointDraft, model?: CatalogModel, providers: ProviderSpec[] = []): { protocol: string; disabled: boolean }[] {
  const spec = providers.find((candidate) => candidate.id === draft.requirements?.provider);
  const supported = model
    ? model.protocols.filter(p => !p.disabled_reason).map(p => p.protocol)
    : endpointProtocols.filter(p => !spec || spec.allowed_protocols.includes(p));
  const options = supported.map(protocol => ({ protocol, disabled: false }));
  // Preserve an invalid persisted/manual value visibly; never silently repair it.
  if (!supported.includes(draft.api_protocol)) options.push({ protocol: draft.api_protocol, disabled: true });
  return options;
}
