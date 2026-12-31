import { describe, expect, it } from "vitest";
import { applyContextWindowChoice, savedReasoningLevel, headerReasoning, endpointReasoningChoice, sharedReasoningLevel, endpointInputWindow, endpointInputChange, capabilityModelForDraft, editEndpoint, endpointCatalogModel, effectiveAllowedReasoning, endpointCapabilityIssue, endpointCapabilityIssueMessage, endpointContextWindowWarning, endpointDraftChanged, endpointReasoningCandidates, endpointImportCommandErrorMessage, endpointImportIssueMessage, endpointLabelForProfile, endpointDraftValid, endpointMatchesProfile, endpointNameForProfile, endpointSaveErrorMessage, formatContextWindowTokens, isValidMaxLlmInputTokens, MODEL_CONTEXT_WINDOW_OPTIONS, MAX_ENDPOINT_CHAIN_LENGTH, moveEndpointInChain, nativeCompactionEnabled, nativeCompactionSupported, parseEndpointWire, REASONING_EFFORT_OPTIONS, sessionReasoningOptions, toggleAllowedReasoning, toggleEndpointInChain, toggleEndpointNativeCompaction, type ModelEndpoint } from "../src/model_endpoints";
import { setLocale } from "../src/i18n";

const endpoint = { id: "one", name: "Production", model: "gpt-4.1", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "https://api.example/v1", max_llm_input_tokens: 100_000, max_llm_output_tokens: 10_000, stream: false, function_calling: true, api_key_configured: true };

describe("shared model endpoints", () => {
  it("matches an endpoint to the complete active Session route", () => {
    expect(endpointMatchesProfile(endpoint, { ...endpoint })).toBe(true);
    expect(endpointMatchesProfile(endpoint, { ...endpoint, base_url: "https://other" })).toBe(false);
    expect(endpointMatchesProfile(endpoint, { ...endpoint, api_key_configured: false })).toBe(false);
    expect(endpointMatchesProfile(endpoint, { ...endpoint, max_llm_input_tokens: 200_000 })).toBe(false);
    expect(endpointMatchesProfile(endpoint, { ...endpoint, max_llm_output_tokens: 20_000 })).toBe(false);
    expect(endpointMatchesProfile(endpoint, { ...endpoint, stream: true })).toBe(false);
  });

  it("resolves only the shared endpoint name for a Session profile", () => {
    expect(endpointNameForProfile([endpoint], { ...endpoint })).toBe("Production");
    expect(endpointNameForProfile([endpoint], { ...endpoint, model: "other-model" })).toBeUndefined();
    expect(endpointNameForProfile([], { ...endpoint })).toBeUndefined();
  });

  it("requires every route field while allowing an empty key", () => {
    expect(endpointDraftValid({ name: "Local", model: "qwen", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://localhost:8000/v1", max_llm_input_tokens: 1_000_000, max_llm_output_tokens: 50_000, stream: true, api_key: "" })).toBe(true);
    expect(endpointDraftValid({ name: "", model: "qwen", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://localhost", max_llm_input_tokens: 100_000, max_llm_output_tokens: 10_000, stream: false })).toBe(false);
    expect(endpointDraftValid({ name: "Custom input window", model: "qwen", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://localhost", max_llm_input_tokens: 128_000, max_llm_output_tokens: 10_000, stream: false })).toBe(true);
    expect(endpointDraftValid({ name: "Invalid", model: "qwen", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://localhost", max_llm_input_tokens: 0, max_llm_output_tokens: 8_000, stream: false })).toBe(false);
    expect(endpointDraftValid({ name: "Invalid", model: "qwen", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://localhost", max_llm_input_tokens: 1.5, max_llm_output_tokens: 8_000, stream: false })).toBe(false);
  });
});

describe("context window options", () => {
  it("keeps preset options and adds 300K", () => {
    expect([...MODEL_CONTEXT_WINDOW_OPTIONS]).toEqual([100_000, 200_000, 300_000, 1_000_000]);
  });

  it("accepts any positive integer token count up to the u32 ceiling", () => {
    expect(isValidMaxLlmInputTokens(1)).toBe(true);
    expect(isValidMaxLlmInputTokens(128_000)).toBe(true);
    expect(isValidMaxLlmInputTokens(4_294_967_295)).toBe(true);
    expect(isValidMaxLlmInputTokens(0)).toBe(false);
    expect(isValidMaxLlmInputTokens(-100)).toBe(false);
    expect(isValidMaxLlmInputTokens(4_294_967_296)).toBe(false);
    expect(isValidMaxLlmInputTokens(Number.NaN)).toBe(false);
  });

  it("formats presets and custom values compactly", () => {
    expect(formatContextWindowTokens(100_000)).toBe("100K");
    expect(formatContextWindowTokens(300_000)).toBe("300K");
    expect(formatContextWindowTokens(1_000_000)).toBe("1M");
    expect(formatContextWindowTokens(2_000_000)).toBe("2M");
    expect(formatContextWindowTokens(131_072)).toBe("131.072K");
    expect(formatContextWindowTokens(500)).toBe("500");
  });
});

describe("Session endpoint labels", () => {
  it("keeps the saved name for a matching profile", () => {
    expect(endpointLabelForProfile([endpoint], endpoint)).toBe("Production");
  });

  it("shows a custom route when the Session retains a different URL", () => {
    const profile = { ...endpoint, base_url: "https://retained.example/v1" };
    expect(endpointLabelForProfile([endpoint], profile)).toBe("自定义配置 · gpt-4.1");
    expect(endpointMatchesProfile(endpoint, profile)).toBe(false);
  });

  it("does not lose the Session configuration when a preset changes or disappears", () => {
    expect(endpointLabelForProfile([], endpoint)).toBe("自定义配置 · gpt-4.1");
    expect(endpointLabelForProfile([endpoint], { ...endpoint, stream: true }))
      .toBe("自定义配置 · gpt-4.1");
  });

  it("reserves unconfigured for missing or empty model profiles", () => {
    expect(endpointLabelForProfile([endpoint], undefined)).toBe("未配置");
    expect(endpointLabelForProfile([], { ...endpoint, model: "  " })).toBe("未配置");
  });
});

describe("stable endpoint binding", () => {
  it("uses the bound ID despite route edits and renames", () => {
    const profile = { ...endpoint, model_endpoint_id: endpoint.id, base_url: "https://old.example/v1" };
    expect(endpointMatchesProfile(endpoint, profile)).toBe(true);
    expect(endpointLabelForProfile([{ ...endpoint, name: "Renamed" }], profile)).toBe("Renamed");
    expect(endpointMatchesProfile({ ...endpoint, id: "other" }, profile)).toBe(false);
  });
});

it("does not silently fall back when the bound endpoint is deleted", () => {
  const profile = { ...endpoint, model_endpoint_id: "deleted" };
  expect(endpointLabelForProfile([endpoint], profile)).toBe("接入点已删除");
  expect(endpointMatchesProfile(endpoint, profile)).toBe(false);
});

import { creationReasoning, resetCreationReasoning, endpointProtocolOptions, canRestoreEndpointTemplateUrl, changeEndpointProtocol, restoreEndpointTemplateReasoning, restoreEndpointTemplateUrl, restoreEndpointTemplateBudget, templateBaseUrl, templateBudgetSuggestion, applyEndpointTemplate, editEndpoint, editEndpointRequirements, functionCallingDefault, initialEndpointRequirements, catalogAcceptsImages, endpointCatalogModel, isImageFileName, type CatalogModel, type ModelEndpointDraft, type ProviderSpec } from "../src/model_endpoints";
const template: CatalogModel = { id:"fixture/model", revision:1, provider:"openai", model:"fixture-model", label:"Fixture", base_url:"https://example.test/v1", efforts:["none","low","high","max"], default_effort:"low", middle_default:false, min_input:3000, max_input:200000, min_output:512, max_output:30000, context_window:230000, protocols:[{protocol:"openai-responses",disabled_reason:null,function_calling:"supported",fixed_effort:null,fixed_reason:null}] };
const blank = (): ModelEndpointDraft => ({ ...endpoint, http_headers:{}, request_fields:{}, allow_cross_origin_redirects:false, requirements:initialEndpointRequirements() });
const providerSpecs: ProviderSpec[] = [
  { id: "openai", allowed_protocols: ["openai-responses", "openai-compatible"], requires_catalog: false },
  { id: "zhipu", allowed_protocols: ["openai-responses", "openai-compatible"], requires_catalog: true },
];
describe("function calling defaults and ownership", () => {
  const modelWith = (support: "supported" | "conditional" | "unsupported" | "unknown"): CatalogModel => ({
    ...template,
    protocols: [{
      protocol: "openai-compatible",
      disabled_reason: null,
      function_calling: support,
      fixed_effort: null,
      fixed_reason: null,
    }],
  });

  it("defaults custom and catalog routes according to the protocol declaration", () => {
    expect(functionCallingDefault(undefined, "openai-compatible")).toBe(true);
    expect(functionCallingDefault(modelWith("supported"), "openai-compatible")).toBe(true);
    expect(functionCallingDefault(modelWith("conditional"), "openai-compatible")).toBe(true);
    expect(functionCallingDefault(modelWith("unknown"), "openai-compatible")).toBe(true);
    expect(functionCallingDefault(modelWith("unsupported"), "openai-compatible")).toBe(false);
    expect(functionCallingDefault(modelWith("unsupported"), "openai-responses")).toBe(true);
  });

  it("never records native_compaction as a template field source", () => {
    // The Core field_sources whitelist (model_requirements.rs FIELDS) rejects
    // any key outside the template-derived requirement fields; an extra key
    // makes every template-created endpoint fail to save with
    // invalid_endpoint_field_source.
    const CORE_FIELD_SOURCES = ["name", "model", "provider", "api_protocol", "base_url", "function_calling", "stream", "reasoning_effort", "allowed_reasoning", "adaptive_reasoning", "max_llm_input_tokens", "max_llm_output_tokens"];
    const applied = applyEndpointTemplate(blank(), { ...modelWith("supported"), id: "fixture/kimi" });
    expect(applied.native_compaction).toBe(false);
    expect(Object.keys(applied.requirements?.field_sources ?? {})).toEqual(
      expect.arrayContaining(["model", "api_protocol", "base_url", "reasoning_effort"]),
    );
    for (const key of Object.keys(applied.requirements?.field_sources ?? {})) {
      expect(CORE_FIELD_SOURCES).toContain(key);
    }
    expect(applied.requirements?.field_sources).not.toHaveProperty("native_compaction");
    // A user toggling the preference keeps it out of the field sources too.
    const toggled = editEndpoint(applied, { native_compaction: true });
    expect(toggled.native_compaction).toBe(true);
    expect(toggled.requirements?.field_sources).not.toHaveProperty("native_compaction");
    expect(endpointDraftChanged(applied, toggled)).toBe(true);
  });

  it("initializes template-owned values and preserves user overrides on ordinary routes", () => {
    const unsupported = modelWith("unsupported");
    const supported = { ...modelWith("supported"), id: "fixture/supported" };
    const initialized = applyEndpointTemplate(blank(), unsupported);
    expect(initialized.function_calling).toBe(false);
    expect(initialized.requirements?.field_sources.function_calling).toBe("template");

    const overridden = editEndpoint(initialized, { function_calling: true });
    expect(overridden.requirements?.field_sources.function_calling).toBe("user");
    const switchedTemplate = applyEndpointTemplate(overridden, supported);
    expect(switchedTemplate.function_calling).toBe(true);
    expect(switchedTemplate.requirements?.field_sources.function_calling).toBe("user");
    expect(changeEndpointProtocol(switchedTemplate, "anthropic", supported).function_calling).toBe(true);
  });

  it("forces Responses on even after a user disabled function calling", () => {
    const ordinary = modelWith("supported");
    const disabled = editEndpoint(applyEndpointTemplate(blank(), ordinary), { function_calling: false });
    const responses = changeEndpointProtocol(disabled, "openai-responses", ordinary);
    expect(responses.function_calling).toBe(true);
    expect(responses.requirements?.field_sources.function_calling).toBe("template");
  });
});

describe("editable endpoint templates", () => {
  it("defaults token budgets from the selected model limits", () => {
    const standard = applyEndpointTemplate(blank(), template);
    expect(standard.max_llm_input_tokens).toBe(200_000);
    expect(standard.max_llm_output_tokens).toBe(20_000);
    expect(standard.requirements?.field_sources.max_llm_input_tokens).toBe("template");
    expect(standard.requirements?.field_sources.max_llm_output_tokens).toBe("template");

    const large = applyEndpointTemplate(blank(), {
      ...template,
      id: "fixture/large",
      max_input: 922_000,
      max_output: 128_000,
      context_window: 1_050_000,
    });
    expect(large.max_llm_input_tokens).toBe(256_000);
    expect(large.max_llm_output_tokens).toBe(20_000);

    const small = applyEndpointTemplate(blank(), {
      ...template,
      id: "fixture/small",
      max_input: 64_000,
      max_output: 8_000,
      context_window: 72_000,
    });
    expect(small.max_llm_input_tokens).toBe(64_000);
    expect(small.max_llm_output_tokens).toBe(8_000);

    const fullWindowModel: CatalogModel = {
      ...template,
      id: "fixture/full-window-input",
      max_input: 262_144,
      max_output: 131_072,
      context_window: 262_144,
    };
    const fullWindowInput = applyEndpointTemplate(blank(), fullWindowModel);
    expect(fullWindowInput.max_llm_input_tokens).toBe(242_144);
    expect(fullWindowInput.max_llm_output_tokens).toBe(20_000);
    expect(fullWindowInput.max_llm_input_tokens + fullWindowInput.max_llm_output_tokens)
      .toBeLessThanOrEqual(fullWindowModel.context_window);
    expect(endpointCapabilityIssue(fullWindowInput, fullWindowModel, providerSpecs)).toBeNull();
  });

  it("suggests a 20K output default and restores either budget field on demand", () => {
    const draft = applyEndpointTemplate(blank(), template);
    expect(templateBudgetSuggestion(template)).toEqual({ input: 200_000, output: 20_000 });
    const manual = editEndpoint(draft, { max_llm_output_tokens: 25_000, max_llm_input_tokens: 150_000 });
    const restoredOutput = restoreEndpointTemplateBudget(manual, template, "max_llm_output_tokens");
    expect(restoredOutput.max_llm_output_tokens).toBe(20_000);
    expect(restoredOutput.requirements?.field_sources.max_llm_output_tokens).toBe("template");
    expect(restoredOutput.max_llm_input_tokens).toBe(150_000); // untouched sibling
    const restoredInput = restoreEndpointTemplateBudget(manual, template, "max_llm_input_tokens");
    expect(restoredInput.max_llm_input_tokens).toBe(200_000);
    expect(restoreEndpointTemplateBudget(manual, undefined, "max_llm_output_tokens")).toBe(manual);
  });

  it("recomputes template-owned budgets but preserves user overrides", () => {
    const first = applyEndpointTemplate(blank(), template);
    const nextModel = {
      ...template,
      id: "fixture/next",
      max_input: 400_000,
      max_output: 6_000,
      context_window: 500_000,
    };
    const switched = applyEndpointTemplate(first, nextModel);
    expect(switched.max_llm_input_tokens).toBe(256_000);
    expect(switched.max_llm_output_tokens).toBe(6_000);

    const manual = editEndpoint(first, {
      max_llm_input_tokens: 123_000,
      max_llm_output_tokens: 5_000,
    });
    const preserved = applyEndpointTemplate(manual, nextModel);
    expect(preserved.max_llm_input_tokens).toBe(123_000);
    expect(preserved.max_llm_output_tokens).toBe(5_000);
  });

  it("suggests fields and preserves all user overrides across a template switch", () => {
    let draft = applyEndpointTemplate(blank(), template);
    expect(draft.model).toBe(template.model);
    expect(draft.requirements?.field_sources.model).toBe("template");
    draft = editEndpoint(draft, {model:"manual-model",base_url:"https://proxy.test/v1",max_llm_output_tokens:25000});
    draft = editEndpointRequirements(draft, {allowed_reasoning:["low"],adaptive_reasoning:false});
    draft = applyEndpointTemplate(draft, {...template,id:"other",model:"other-model",default_effort:"high"});
    expect(draft.model).toBe("manual-model");
    // A user-owned address (custom proxy) survives the template switch; the
    // editor offers "Restore default URL" separately instead of overwriting.
    expect(draft.base_url).toBe("https://proxy.test/v1");
    expect(draft.requirements?.field_sources.base_url).toBe("user");
    expect(draft.max_llm_output_tokens).toBe(25000);
    expect(draft.requirements?.allowed_reasoning).toEqual(["low"]);
    expect(draft.requirements?.adaptive_reasoning).toBe(false);
    expect(draft.reasoning_effort).toBe("high"); // invalid combination stays visible, not silently repaired
    expect(applyEndpointTemplate(draft)).toEqual({...draft,catalog_id:null});
  });
  it("migrates legacy values as user-owned without treating absent capability fields as overrides", () => {
    const legacy = {...blank(),id:"old",api_key_configured:false,private_ca_configured:false,catalog_id:template.id};
    delete legacy.requirements;
    const requirements = initialEndpointRequirements(legacy,[template]);
    expect(requirements.provider).toBe("openai");
    expect(requirements.field_sources.model).toBe("user");
    expect(requirements.field_sources.provider).toBeUndefined();
    expect(requirements.field_sources.allowed_reasoning).toBeUndefined();
    expect(requirements.field_sources.adaptive_reasoning).toBeUndefined();
    expect(initialEndpointRequirements({...legacy,catalog_id:"unknown"},[template]).provider).toBeUndefined();
    const migrated = {...legacy, requirements};
    const reapplied = applyEndpointTemplate(migrated,template);
    expect(reapplied.model).toBe(legacy.model);
    expect(reapplied.requirements?.provider).toBe(template.provider);
    expect(reapplied.requirements?.allowed_reasoning).toEqual(template.efforts);
    expect(reapplied.requirements?.adaptive_reasoning).toBe(true);
    const copy = initialEndpointRequirements({...legacy,requirements});
    copy.field_sources.model = "template";
    expect(requirements.field_sources.model).toBe("user");
  });

  it("repairs an unsupported legacy daily level as soon as a template is selected", () => {
    const glm53 = {
      ...template,
      id: "z-glm5.3",
      provider: "zhipu",
      model: "glm-5.3",
      efforts: ["low", "high", "max"],
      default_effort: "max",
      protocols: [{ ...template.protocols[0], protocol: "openai-compatible" }],
    };
    const legacy = {
      ...blank(),
      model: "glm-5.3",
      reasoning_effort: "medium",
      requirements: {
        version: 1,
        field_sources: { model: "user" as const, reasoning_effort: "user" as const },
      },
    };
    const applied = applyEndpointTemplate(legacy, glm53);
    expect(applied.reasoning_effort).toBe("max");
    expect(applied.requirements?.allowed_reasoning).toEqual(["low", "high", "max"]);
    expect(applied.requirements?.field_sources.reasoning_effort).toBe("template");
    expect(endpointCapabilityIssue(applied, glm53)).toBeNull();
  });

  it("preserves a supported user daily level when selecting a template", () => {
    const glm53 = {
      ...template,
      id: "z-glm5.3",
      provider: "zhipu",
      model: "glm-5.3",
      efforts: ["low", "high", "max"],
      default_effort: "max",
      protocols: [{ ...template.protocols[0], protocol: "openai-compatible" }],
    };
    const manual = editEndpoint(blank(), { model: "glm-5.3", reasoning_effort: "high" });
    const applied = applyEndpointTemplate(manual, glm53);
    expect(applied.reasoning_effort).toBe("high");
    expect(applied.requirements?.field_sources.reasoning_effort).toBe("user");
  });

  it("previews the template capability once the migration carries the template provider, like the Core resolves it", () => {
    const legacyDraft = {
      ...blank(),
      catalog_id: template.id,
      model: template.model,
      requirements: { version: 1, field_sources: { model: "user" as const } },
    };
    // v1 with no provider: the Core resolves no catalog model, so neither
    // does the preview — a stale preset id is not a substitute for identity.
    expect(capabilityModelForDraft(legacyDraft, [template])).toBeUndefined();
    expect(capabilityModelForDraft({
      ...legacyDraft,
      requirements: { ...legacyDraft.requirements, provider: template.provider },
    }, [template])).toBe(template);
    expect(capabilityModelForDraft({ ...legacyDraft, model: "manual-model" }, [template])).toBeUndefined();
  });

  it("keeps max available in the generic reasoning fallback", () => {
    expect(REASONING_EFFORT_OPTIONS).toContain("max");
  });

  it("admits Zhipu Responses through the provider gate while catalog profiles decide", () => {
    const dual: CatalogModel = {
      ...template,
      id: "z-glm-dual",
      provider: "zhipu",
      model: "glm-dual",
      label: "Dual",
      base_url: "https://open.bigmodel.cn/api/paas/v4",
      efforts: ["low", "high", "max"],
      default_effort: "max",
      protocols: [
        { protocol: "openai-compatible", disabled_reason: null, function_calling: "supported", fixed_effort: null, fixed_reason: null },
        { protocol: "openai-responses", disabled_reason: null, function_calling: "supported", fixed_effort: null, fixed_reason: null, base_url: "https://open.bigmodel.cn/api/v1" },
      ],
    };
    const draft = editEndpointRequirements(editEndpoint(blank(), {
      catalog_id: dual.id,
      model: dual.model,
      api_protocol: "openai-responses",
      base_url: "https://open.bigmodel.cn/api/v1",
      reasoning_effort: "max",
    }), { provider: "zhipu", allowed_reasoning: ["low", "high", "max"] });
    expect(endpointCapabilityIssue(draft, dual, providerSpecs)).toBeNull();
    const chatOnly = { ...dual, protocols: [dual.protocols[0]] };
    expect(endpointCapabilityIssue(draft, chatOnly, providerSpecs)?.code).toBe("protocol_unsupported");
    expect(endpointCapabilityIssue({ ...draft, api_protocol: "anthropic" }, dual, providerSpecs)?.code).toBe("provider_protocol_unsupported");
    expect(endpointCapabilityIssue({ ...draft, catalog_id: undefined, model: "glm-air" }, undefined, providerSpecs)?.code).toBe("model_capabilities_missing");
    expect(endpointCapabilityIssue({ ...draft, requirements: { ...draft.requirements!, provider: undefined } }, dual, providerSpecs)).toBeNull();
  });

  it("switches the template base URL by value even when the address was entered manually", () => {
    const dual: CatalogModel = {
      ...template,
      id: "z-glm-dual",
      provider: "zhipu",
      model: "glm-dual",
      label: "Dual",
      base_url: "https://open.bigmodel.cn/api/paas/v4",
      protocols: [
        { protocol: "openai-compatible", disabled_reason: null, function_calling: "supported", fixed_effort: null, fixed_reason: null },
        { protocol: "openai-responses", disabled_reason: null, function_calling: "supported", fixed_effort: null, fixed_reason: null, base_url: "https://open.bigmodel.cn/api/v1" },
      ],
    };
    const manual = editEndpoint(blank(), {
      catalog_id: dual.id,
      model: dual.model,
      api_protocol: "openai-compatible",
      base_url: "https://open.bigmodel.cn/api/paas/v4",
    });
    const switched = changeEndpointProtocol(manual, "openai-responses", dual);
    expect(switched.base_url).toBe("https://open.bigmodel.cn/api/v1");
    expect(switched.requirements?.field_sources.base_url).toBe("template");
    const proxy = editEndpoint(manual, { base_url: "https://proxy.example.test/v1" });
    expect(changeEndpointProtocol(proxy, "openai-responses", dual).base_url).toBe("https://proxy.example.test/v1");
  });
  it("does not infer provider from a URL or inherit missing capabilities", () => {
    const draft = editEndpoint(blank(),{base_url:"https://open.bigmodel.cn/api/paas/v4",model:"glm-future"});
    expect(draft.requirements?.provider).toBeUndefined();
    expect(draft.requirements?.allowed_reasoning).toBeUndefined();
  });
});

const protocolTemplate: CatalogModel = {...template, protocols: [
  {...template.protocols[0], base_url:"https://responses.example.test/v1"},
  {...template.protocols[0], protocol:"openai-compatible", base_url:"https://chat.example.test/v2"},
]};
describe("protocol-specific template URLs", () => {
  it("follows both directions while retaining template ownership", () => {
    const first = applyEndpointTemplate(blank(), protocolTemplate);
    expect(first.base_url).toBe(protocolTemplate.protocols[0].base_url);
    const chat = changeEndpointProtocol(first, "openai-compatible", protocolTemplate);
    expect(chat.base_url).toBe(protocolTemplate.protocols[1].base_url);
    expect(chat.requirements?.field_sources.base_url).toBe("template");
    expect(changeEndpointProtocol(chat,"openai-responses",protocolTemplate).base_url).toBe(first.base_url);
    expect(first.api_protocol).toBe("openai-responses");
  });
  it("follows per-protocol template addresses while preserving custom values", () => {
    const first = applyEndpointTemplate(blank(), protocolTemplate);
    const custom = editEndpoint(first,{base_url:"https://proxy.test/v1"});
    expect(changeEndpointProtocol(custom,"openai-compatible",protocolTemplate).base_url).toBe("https://proxy.test/v1");
    const official = editEndpoint(first,{base_url:first.base_url});
    const switched = changeEndpointProtocol(official,"openai-compatible",protocolTemplate);
    expect(switched.base_url).toBe(protocolTemplate.protocols[1].base_url);
    expect(switched.requirements?.field_sources.base_url).toBe("template");
    expect(changeEndpointProtocol(editEndpoint(first,{base_url:""}),"openai-compatible",protocolTemplate).base_url).toBe("");
  });
  it("restores the current protocol URL and resumes following", () => {
    let draft = editEndpoint(applyEndpointTemplate(blank(),protocolTemplate),{base_url:"https://proxy.test/v1"});
    draft = changeEndpointProtocol(draft,"openai-compatible",protocolTemplate);
    draft = restoreEndpointTemplateUrl(draft,protocolTemplate);
    expect(draft.base_url).toBe(protocolTemplate.protocols[1].base_url);
    expect(draft.requirements?.field_sources.base_url).toBe("template");
    expect(changeEndpointProtocol(draft,"openai-responses",protocolTemplate).base_url).toBe(protocolTemplate.protocols[0].base_url);
  });
  it("uses an explicit protocol when applying a new template", () => {
    const draft = applyEndpointTemplate(editEndpoint(blank(),{api_protocol:"openai-compatible"}),protocolTemplate);
    expect(draft.base_url).toBe(protocolTemplate.protocols[1].base_url);
  });
  it("does not guess URLs for absent protocols or detached templates", () => {
    const draft = applyEndpointTemplate(blank(),protocolTemplate);
    expect(templateBaseUrl(protocolTemplate,"anthropic")).toBeUndefined();
    expect(changeEndpointProtocol(draft,"anthropic",protocolTemplate).base_url).toBe(draft.base_url);
    const detached = applyEndpointTemplate(draft);
    expect(changeEndpointProtocol(detached,"openai-compatible",protocolTemplate).base_url).toBe(draft.base_url);
    expect(changeEndpointProtocol(draft,"openai-compatible").base_url).toBe(draft.base_url);
  });
  it("keeps a user address when switching to a different template", () => {
    const legacy = editEndpoint(blank(), { model: "legacy-model", base_url: "https://open.bigmodel.cn/api/coding/paas/v4", api_protocol: "openai-compatible" });
    const applied = applyEndpointTemplate(legacy, protocolTemplate);
    expect(applied.base_url).toBe("https://open.bigmodel.cn/api/coding/paas/v4");
    expect(applied.requirements?.field_sources.base_url).toBe("user");
    // Restoring explicitly adopts the template address again.
    expect(restoreEndpointTemplateUrl(applied, protocolTemplate).base_url).toBe(protocolTemplate.protocols[1].base_url);
    expect(changeEndpointProtocol(applied, "openai-responses", protocolTemplate).base_url).toBe("https://open.bigmodel.cn/api/coding/paas/v4");
  });

  it("keeps a custom address when re-applying the same template", () => {
    const first = applyEndpointTemplate(blank(), protocolTemplate);
    const proxied = editEndpoint(first, { base_url: "https://proxy.test/v1" });
    const again = applyEndpointTemplate(proxied, protocolTemplate);
    expect(again.base_url).toBe("https://proxy.test/v1");
    expect(again.requirements?.field_sources.base_url).toBe("user");
  });

  it("keeps a shared model address across protocol switches", () => {
    const shared: CatalogModel = { ...template, protocols: [
      { protocol: "openai-responses", disabled_reason: null, function_calling: "supported", fixed_effort: null, fixed_reason: null },
      { protocol: "openai-compatible", disabled_reason: null, function_calling: "supported", fixed_effort: null, fixed_reason: null },
    ] };
    const draft = applyEndpointTemplate(blank(), shared);
    expect(draft.base_url).toBe(template.base_url);
    const chat = changeEndpointProtocol(draft, "openai-compatible", shared);
    expect(chat.base_url).toBe(template.base_url);
    expect(chat.requirements?.field_sources.base_url).toBe("template");
  });

  it("uses per-protocol entries and falls back to the model address per protocol", () => {
    const mixed: CatalogModel = { ...template, protocols: [
      { protocol: "openai-responses", disabled_reason: null, function_calling: "supported", fixed_effort: null, fixed_reason: null, base_url: "https://responses.mixed.test/v1" },
      { protocol: "openai-compatible", disabled_reason: null, function_calling: "supported", fixed_effort: null, fixed_reason: null },
    ] };
    const draft = applyEndpointTemplate(blank(), mixed);
    expect(draft.base_url).toBe("https://responses.mixed.test/v1");
    const chat = changeEndpointProtocol(draft, "openai-compatible", mixed);
    expect(chat.base_url).toBe(template.base_url);
    expect(changeEndpointProtocol(chat, "openai-responses", mixed).base_url).toBe("https://responses.mixed.test/v1");
  });

  it("trims whitespace when matching template addresses during a protocol switch", () => {
    const spaced = editEndpoint(applyEndpointTemplate(blank(), protocolTemplate), { base_url: " https://responses.example.test/v1 " });
    const switched = changeEndpointProtocol(spaced, "openai-compatible", protocolTemplate);
    expect(switched.base_url).toBe(protocolTemplate.protocols[1].base_url);
    expect(switched.requirements?.field_sources.base_url).toBe("template");
  });

  it("keeps the address when the target template has none for the user protocol", () => {
    const chatOnly: CatalogModel = { ...template, protocols: [protocolTemplate.protocols[1]] };
    const legacy = editEndpoint(blank(), { api_protocol: "openai-responses", base_url: "https://proxy.test/v1" });
    const applied = applyEndpointTemplate(legacy, chatOnly);
    expect(applied.base_url).toBe("https://proxy.test/v1");
    expect(applied.requirements?.field_sources.base_url).toBe("user");
  });

  it("falls back to the model URL and still follows known template values for legacy endpoints", () => {
    expect(templateBaseUrl(template,"openai-responses")).toBe(template.base_url);
    const draft = {...applyEndpointTemplate(blank(),protocolTemplate),requirements:undefined};
    expect(changeEndpointProtocol(draft,"openai-compatible",protocolTemplate).base_url).toBe(protocolTemplate.protocols[1].base_url);
  });
});

describe("default URL restore visibility", () => {
  it("hides restore for the current combination default, regardless of provenance", () => {
    const draft = applyEndpointTemplate(blank(),protocolTemplate);
    expect(canRestoreEndpointTemplateUrl(draft,protocolTemplate)).toBe(false);
    expect(canRestoreEndpointTemplateUrl(editEndpoint(draft,{base_url:draft.base_url}),protocolTemplate)).toBe(false);
    expect(canRestoreEndpointTemplateUrl(changeEndpointProtocol(draft,"openai-compatible",protocolTemplate),protocolTemplate)).toBe(false);
    expect(canRestoreEndpointTemplateUrl(applyEndpointTemplate(blank(),template),template)).toBe(false);
  });
  it("shows only for a different value with a known default and hides again after restore", () => {
    const draft = editEndpoint(applyEndpointTemplate(blank(),protocolTemplate),{base_url:"https://proxy.test/v1"});
    expect(canRestoreEndpointTemplateUrl(draft,protocolTemplate)).toBe(true);
    expect(canRestoreEndpointTemplateUrl({...draft,base_url:""},protocolTemplate)).toBe(true);
    expect(canRestoreEndpointTemplateUrl(restoreEndpointTemplateUrl(draft,protocolTemplate),protocolTemplate)).toBe(false);
    expect(canRestoreEndpointTemplateUrl(draft)).toBe(false);
    expect(canRestoreEndpointTemplateUrl({...draft,api_protocol:"anthropic"},protocolTemplate)).toBe(false);
    const manual = editEndpoint(draft,{base_url:protocolTemplate.protocols[0].base_url!});
    const followed = changeEndpointProtocol(manual,"openai-compatible",protocolTemplate);
    expect(followed.base_url).toBe(protocolTemplate.protocols[1].base_url);
    expect(canRestoreEndpointTemplateUrl(followed,protocolTemplate)).toBe(false);
  });
});

describe("endpoint protocol choices", () => {
  it("offers only implemented model protocols, not the generic list", () => {
    const draft = applyEndpointTemplate(blank(),protocolTemplate);
    expect(endpointProtocolOptions(draft,protocolTemplate)).toEqual([
      {protocol:"openai-responses",disabled:false},{protocol:"openai-compatible",disabled:false},
    ]);
    expect(endpointProtocolOptions(draft,template)).toEqual([{protocol:"openai-responses",disabled:false}]);
  });
  it("retains unsupported current values as disabled rather than changing them", () => {
    const draft = editEndpoint(applyEndpointTemplate(blank(),template),{api_protocol:"anthropic"});
    expect(endpointProtocolOptions(draft,template)).toEqual([
      {protocol:"openai-responses",disabled:false},{protocol:"anthropic",disabled:true},
    ]);
    expect(draft.api_protocol).toBe("anthropic");
    const constrained = {...protocolTemplate, protocols:protocolTemplate.protocols.map(p=>({...p,disabled_reason:p.protocol==="openai-compatible"?"Unavailable":null}))};
    expect(endpointProtocolOptions({...draft,api_protocol:"openai-compatible"},constrained).at(-1)).toEqual({protocol:"openai-compatible",disabled:true});
  });
  it("keeps generic choices for custom services but respects declared providers", () => {
    expect(endpointProtocolOptions(blank()).filter(p=>!p.disabled)).toHaveLength(3);
    const draft = applyEndpointTemplate(blank(),template);
    expect(endpointProtocolOptions(draft,undefined,providerSpecs).some(p=>p.protocol==="anthropic")).toBe(false);
    const zhipu = {...draft,api_protocol:"openai-compatible",requirements:{...draft.requirements!,provider:"zhipu"}};
    expect(endpointProtocolOptions(zhipu,undefined,providerSpecs)).toEqual([{protocol:"openai-compatible",disabled:false},{protocol:"openai-responses",disabled:false}]);
  });
});


describe("reasoning availability editing", () => {
  it("shows inherited known-model levels before the first edit", () => {
    expect(effectiveAllowedReasoning(null, ["none", "low", "medium", "high"], "medium"))
      .toEqual(["none", "low", "medium", "high"]);
    expect(effectiveAllowedReasoning(undefined, undefined, "medium"))
      .toEqual(["medium"]);
  });

  it("starts the first toggle from inherited model capabilities", () => {
    expect(toggleAllowedReasoning(
      null,
      ["none", "low", "medium", "high"],
      "medium",
      "medium",
      "low",
      false,
    )).toEqual({
      allowedReasoning: ["none", "medium", "high"],
      dailyReasoning: "medium",
    });
  });

  it("moves the daily level when its chip is removed", () => {
    expect(toggleAllowedReasoning(
      ["none", "low", "medium"],
      ["none", "low", "medium", "high"],
      "medium",
      "medium",
      "medium",
      false,
    )).toEqual({
      allowedReasoning: ["none", "low"],
      dailyReasoning: "none",
    });
  });

  it("does not allow the last available level to become an empty invalid set", () => {
    expect(toggleAllowedReasoning(
      ["low"],
      undefined,
      "low",
      undefined,
      "low",
      false,
    )).toEqual({ allowedReasoning: ["low"], dailyReasoning: "low" });
  });
  it("keeps recognized custom levels in semantic strength order regardless of click order", () => {
    expect(toggleAllowedReasoning(
      ["medium", "high"],
      undefined,
      "medium",
      undefined,
      "low",
      true,
    )).toEqual({ allowedReasoning: ["low", "medium", "high"], dailyReasoning: "medium" });
  });

  it("preserves user-declared order when custom levels have unknown semantics", () => {
    expect(toggleAllowedReasoning(
      ["balanced", "deep"],
      undefined,
      "balanced",
      undefined,
      "fast",
      true,
    )).toEqual({ allowedReasoning: ["balanced", "deep", "fast"], dailyReasoning: "balanced" });
  });
});


describe("endpoint editor change tracking", () => {
  const savedDraft = (): ModelEndpointDraft => ({
    ...blank(),
    id: "saved",
    name: "Saved endpoint",
    http_headers: { Authorization: "Bearer token", "X-Mode": "fast" },
    request_fields: { metadata: { enabled: true }, priority: 1 },
    api_key: "secret",
    private_ca_pem: "certificate",
  });

  it("keeps an unchanged draft disabled despite object key order", () => {
    const initial = savedDraft();
    const current = structuredClone(initial);
    current.http_headers = { "X-Mode": "fast", Authorization: "Bearer token" };
    current.request_fields = { priority: 1, metadata: { enabled: true } };
    expect(endpointDraftChanged(initial, current)).toBe(false);
  });

  it("treats template ownership as a persistent behavior change", () => {
    const initial = savedDraft();
    const current = structuredClone(initial);
    current.requirements!.field_sources.name = "template";
    expect(endpointDraftChanged(initial, current)).toBe(true);
  });

  it("enables save for a real edit and disables it again after restoring the initial value", () => {
    const initial = savedDraft();
    expect(endpointDraftChanged(initial, { ...initial, name: "Changed" })).toBe(true);
    expect(endpointDraftChanged(initial, { ...initial, name: initial.name })).toBe(false);
  });

  it("restores template reasoning levels and template ownership together", () => {
    const initial = applyEndpointTemplate(blank(), template);
    const manual = editEndpointRequirements(initial, { allowed_reasoning: ["low"] });
    const restored = restoreEndpointTemplateReasoning(manual, template);
    expect(restored.requirements?.allowed_reasoning).toEqual(template.efforts);
    expect(restored.requirements?.field_sources.allowed_reasoning).toBe("template");
    expect(restored.reasoning_effort).toBe("low");
    expect(restoreEndpointTemplateReasoning(manual, { ...template, id: "other" })).toBe(manual);
  });

  it("repairs an unsupported legacy daily level when restoring template reasoning", () => {
    const glm53 = {
      ...template,
      id: "z-glm5.3",
      model: "glm-5.3",
      provider: "zhipu",
      efforts: ["low", "high", "max"],
      default_effort: "max",
    };
    const legacy = {
      ...blank(),
      catalog_id: glm53.id,
      model: glm53.model,
      reasoning_effort: "medium",
      requirements: {
        version: 1,
        field_sources: { model: "user" as const, reasoning_effort: "user" as const },
      },
    };
    const restored = restoreEndpointTemplateReasoning(legacy, glm53);
    expect(restored.reasoning_effort).toBe("max");
    expect(restored.requirements?.allowed_reasoning).toEqual(["low", "high", "max"]);
    expect(restored.requirements?.field_sources.allowed_reasoning).toBe("template");
    expect(restored.requirements?.field_sources.reasoning_effort).toBe("template");
  });
});


describe("endpoint capability feedback", () => {
  it("classifies model constraints without exposing catalog reason text", () => {
    const draft = applyEndpointTemplate(blank(), template);
    const fixed = { ...template, protocols: [{ ...template.protocols[0], fixed_effort: "none", fixed_reason: "内部目录说明" }] };
    const issue = endpointCapabilityIssue(draft, fixed);
    expect(issue).toEqual({ code: "fixed_reasoning", level: "none" });
    setLocale("zh");
    expect(endpointCapabilityIssueMessage(issue!)).toBe("此协议要求日常推理档位为 none。");
    expect(endpointCapabilityIssueMessage(issue!)).not.toContain("内部目录说明");
  });

  it("provides precise localized budget feedback", () => {
    const draft = { ...applyEndpointTemplate(blank(), template), max_llm_input_tokens: 220_000, max_llm_output_tokens: 20_000 };
    const issue = endpointCapabilityIssue(draft, template);
    expect(issue).toEqual({ code: "input_budget" });
    setLocale("en");
    expect(endpointCapabilityIssueMessage(issue!)).toBe("The input token budget is outside this model’s supported range.");
    setLocale("zh");
  });

  it("localizes import diagnostics and safely hides unknown internal details", () => {
    setLocale("zh");
    expect(endpointImportIssueMessage("claude_thinking_tokens_not_imported"))
      .toContain("固定思考 token 预算");
    expect(endpointImportIssueMessage("codex_provider_wire_api_unsupported:zai:future-wire"))
      .toContain("API 协议");
    expect(endpointImportIssueMessage("unexpected_internal_detail:/private/path"))
      .toBe("部分配置无法完整导入，已安全跳过。");
    expect(endpointImportIssueMessage("unexpected_internal_detail:/private/path"))
      .not.toContain("private/path");
    setLocale("en");
    expect(endpointImportIssueMessage("claude_effort_level_not_imported"))
      .toContain("cannot be converted directly");
    setLocale("zh");
  });

  it("maps import command failures without exposing internal codes or paths", () => {
    setLocale("zh");
    expect(endpointImportCommandErrorMessage("scan", "model_endpoint_import_directory_required"))
      .toBe("请至少填写一个配置目录。");
    expect(endpointImportCommandErrorMessage("scan", "model_endpoint_import_home_user_unsupported:~other"))
      .not.toContain("~other");
    expect(endpointImportCommandErrorMessage("scan", "unexpected:/private/path"))
      .toBe("请确认配置目录存在且可读取，然后重试。");
    expect(endpointImportCommandErrorMessage("apply", "model_endpoint_import_candidate_not_found:private-id"))
      .toBe("扫描结果已失效。请重新扫描后再导入。");
    expect(endpointImportCommandErrorMessage("apply", "unexpected:secret"))
      .toBe("暂时无法导入所选模型。请重新扫描后重试。");
    setLocale("en");
    expect(endpointImportCommandErrorMessage("apply", "model_endpoint_import_selection_empty"))
      .toBe("Select at least one model to import.");
    setLocale("zh");
  });

  it("maps known save failures and safely hides unknown internal details", () => {
    setLocale("zh");
    expect(endpointSaveErrorMessage("model_endpoint_name_conflict")).toBe("已有同名接入点。请使用其他名称。");
    expect(endpointSaveErrorMessage("daily_reasoning_not_in_allowed_set")).toContain("推理设置");
    expect(endpointSaveErrorMessage("model_endpoint_store_write_failed:private/path")).not.toContain("private/path");
    expect(endpointSaveErrorMessage("unexpected_internal_detail:secret")).toBe("请检查配置后重试。");
    setLocale("en");
    expect(endpointSaveErrorMessage("catalog_token_budget_out_of_range")).toContain("token budget");
    setLocale("zh");
  });
});

describe("header reasoning chip: saved level and transient tint", () => {
  // Active route: Host-resolved level first. Without it, fall back to the
  // Agent's per-endpoint record, endpoint setting, then catalog default.
  const chipModel = { id:"fixture/model", revision:1, provider:"openai", model:"fixture-model", label:"Fixture", base_url:"", efforts:["low","medium","high"], default_effort:"high", middle_default:false, min_input:3000, max_input:200000, min_output:512, max_output:30000, context_window:230000, protocols:[] };
  const chipCatalog = [chipModel];
  const chipEndpoint = { id:"one", name:"Chip", api_protocol:"openai-responses", response_protocol:"xml", base_url:"https://example.test/v1", catalog_id: chipModel.id, model: chipModel.model, requirements: { version: 1, provider: "openai" }, reasoning_effort: "medium" };

  it("follows the Host precedence for the saved level", () => {
    // Older Host with no effective value: keep the per-endpoint selection.
    expect(savedReasoningLevel({ endpoint_reasoning_efforts: { one: "xhigh" }, reasoning_effort: null }, "one", chipEndpoint, chipCatalog)).toBe("xhigh");
    // A legacy profile without route IDs can still carry an effective value.
    expect(savedReasoningLevel({ endpoint_reasoning_efforts: {}, reasoning_effort: "low" }, "one", chipEndpoint, chipCatalog)).toBe("low");
    // Nothing chosen by the Agent: the endpoint's own saved level is what the request uses.
    expect(savedReasoningLevel({ endpoint_reasoning_efforts: {}, reasoning_effort: null }, "one", chipEndpoint, chipCatalog)).toBe("medium");
    // The endpoint saved none either: Core falls back to the catalog default.
    expect(savedReasoningLevel(undefined, "one", { ...chipEndpoint, reasoning_effort: undefined }, chipCatalog)).toBe("high");
    // No endpoint at all (deleted / unbound): nothing to compare against.
    expect(savedReasoningLevel(undefined, null, undefined, chipCatalog)).toBe("");
  });

  it("prefers the active Host level over a stale override after capabilities narrow", () => {
    const profile = {
      model_endpoint_id: "primary", active_model_endpoint_id: "one",
      endpoint_reasoning_efforts: { one: "high" }, reasoning_effort: "low",
    };
    const options = ["low", "medium"];
    const endpoint = { ...chipEndpoint, requirements: { ...chipEndpoint.requirements, allowed_reasoning: options } };
    const catalog = [{ ...chipModel, default_effort: "medium" }];
    const baseline = savedReasoningLevel(profile, "one", endpoint, catalog);
    expect(baseline).toBe("low");
    expect(headerReasoning(undefined, "one", 7, baseline, options, "medium"))
      .toEqual({ value: "low", transient: false });
    // The active route's effective low must not leak into the primary or other standby rows.
    expect(savedReasoningLevel(profile, "primary", chipEndpoint, catalog)).toBe("medium");
    expect(savedReasoningLevel({ ...profile, reasoning_effort: null }, "one", chipEndpoint, catalog)).toBe("high");
  });

  const token = { session_id: "agent", turn_id: "turn", epoch: 1 };
  const active = {
    state: "active", token, stop_requested: false, input_admission: "open",
    activity: { kind: "waiting_model", round: 1 },
  } as const;
  const request = { endpoint_id: "one", effort: "high", selection_revision: 7 };
  const saved = savedReasoningLevel({ endpoint_reasoning_efforts: {}, reasoning_effort: null }, "one", chipEndpoint, chipCatalog);
  const display = (reasoning?: typeof request & { model_adjusted?: boolean }) =>
    headerReasoning({ ...active, reasoning }, "one", 7, saved, chipModel.efforts, chipModel.default_effort);

  it("shows the current request but never infers a model step from a different level", () => {
    expect(display()).toEqual({ value: "medium", transient: false });
    expect(display({ ...request, effort: "medium" })).toEqual({ value: "medium", transient: false });
    expect(display(request)).toEqual({ value: "high", transient: false }); // legacy Host
    expect(display({ ...request, model_adjusted: false })).toEqual({ value: "high", transient: false }); // critical only
    expect(display({ ...request, model_adjusted: true })).toEqual({ value: "high", transient: true });
    expect(display({ ...request, effort: "low", model_adjusted: true })).toEqual({ value: "low", transient: true });
  });

  it("drops the marker on a stale route, selection, fallback label or finished Turn", () => {
    const adjusted = { ...request, model_adjusted: true };
    const normal = { value: "medium", transient: false };
    expect(display({ ...adjusted, selection_revision: 6 })).toEqual(normal);
    expect(display({ ...adjusted, endpoint_id: "old" })).toEqual(normal);
    // Even if the stale effort and the saved label happen to be identical.
    expect(display({ ...adjusted, selection_revision: 6, effort: saved })).toEqual(normal);
    expect(display({ ...adjusted, effort: "unsupported" })).toEqual(normal);
    const finished = { state: "finished", token, outcome: { kind: "completed" } } as const;
    expect(headerReasoning(finished, "one", 7, saved, chipModel.efforts, "high")).toEqual(normal);
    expect(headerReasoning(undefined, "one", 7, saved, chipModel.efforts, "high")).toEqual(normal);
  });

  it("follows the active endpoint from primary max to catalog high, not a model adjustment", () => {
    const levels = ["low", "medium", "high", "xhigh", "max"];
    const primary = { ...chipEndpoint, reasoning_effort: "max" };
    const backup = { ...chipEndpoint, id: "two", reasoning_effort: undefined };
    const baseline = savedReasoningLevel({ reasoning_effort: null }, "two", backup, chipCatalog);
    expect(baseline).toBe("high");
    const from = savedReasoningLevel({ reasoning_effort: "max" }, "one", primary, chipCatalog);
    const previous = { ...request, effort: "max" };
    const live = { ...request, endpoint_id: "two" };
    expect(headerReasoning({ ...active, reasoning: previous }, "one", 7, from, levels, "high"))
      .toEqual({ value: "max", transient: false });
    const normal = { value: "high", transient: false };
    expect(headerReasoning({ ...active, reasoning: previous }, "two", 7, baseline, levels, "high")).toEqual(normal);
    expect(headerReasoning({ ...active, reasoning: live }, "two", 7, baseline, levels, "high")).toEqual(normal);
    // An older Host retaining the old scalar still must not tint a normal fallback request.
    expect(headerReasoning({ ...active, reasoning: live }, "two", 7, from, levels, "high")).toEqual(normal);
    const reasoning = { ...live, effort: "xhigh", model_adjusted: true };
    expect(headerReasoning({ ...active, reasoning }, "two", 7, baseline, levels, "high"))
      .toEqual({ value: "xhigh", transient: true });
    expect(headerReasoning(undefined, "two", 7, baseline, levels, "high")).toEqual(normal);
  });
});

describe("documented image input modalities", () => {
  const catalog: CatalogModel[] = [
    { ...template, id: "z-glm5.3", provider: "zhipu", model: "glm-5.3", input_modalities: ["text"] },
    { ...template, id: "z-glm5.3-flash", provider: "zhipu", model: "glm-5.3-flash", input_modalities: ["text", "image", "video", "file"] },
    { ...template, id: "legacy" },
  ];

  it("surfaces image support from documented modalities and stays permissive when unknown", () => {
    expect(catalogAcceptsImages(catalog[0])).toBe(false);
    expect(catalogAcceptsImages(catalog[1])).toBe(true);
    expect(catalogAcceptsImages(catalog[2])).toBeUndefined();
    expect(catalogAcceptsImages(undefined)).toBeUndefined();
  });

  it("resolves the catalog entry the way the Core does: v1 by provider plus model only, v0 by preset id", () => {
    const v1 = (patch: Record<string, unknown>) => ({ ...endpoint, requirements: { version: 1, provider: "zhipu", allowed_reasoning: null, adaptive_reasoning: null, field_sources: {}, ...patch } }) as never;
    // v1: exact provider + model keeps the preset's facts.
    expect(endpointCatalogModel({ ...v1({}), model: "glm-5.3", catalog_id: "z-glm5.3" } as never, catalog)?.id).toBe("z-glm5.3");
    // v1: a stale preset id never wins when the model is not in the catalog
    // (the Core resolves no catalog model here either).
    expect(endpointCatalogModel({ ...v1({}), model: "not-in-catalog", catalog_id: "z-glm5.3-flash" } as never, catalog)).toBeUndefined();
    // v1: switching the provider with the model unchanged is a miss, not the old template.
    expect(endpointCatalogModel({ ...v1({ provider: "openai" }), model: "glm-5.3", catalog_id: "z-glm5.3" } as never, catalog)).toBeUndefined();
    // v1 with the provider cleared ("generic") has no catalog model at all.
    expect(endpointCatalogModel({ ...v1({ provider: null }), model: "glm-5.3", catalog_id: "z-glm5.3" } as never, catalog)).toBeUndefined();
    // v0: the preset id is the provider's only derivation and still resolves.
    expect(endpointCatalogModel({ ...endpoint, model: "glm-5.3", catalog_id: "z-glm5.3", requirements: { version: 0 } } as never, catalog)?.id).toBe("z-glm5.3");
    expect(endpointCatalogModel({ ...endpoint, catalog_id: "unknown-id" } as never, catalog)).toBeUndefined();
    expect(endpointCatalogModel(undefined, catalog)).toBeUndefined();
    // The editor preview follows the same rule as a saved endpoint.
    expect(capabilityModelForDraft({ ...blank(), model: "glm-5.3", catalog_id: "z-glm5.3", requirements: { ...initialEndpointRequirements(), version: 1, provider: "zhipu" } } as never, catalog)?.id).toBe("z-glm5.3");
    expect(capabilityModelForDraft({ ...blank(), model: "glm-5.3", catalog_id: "z-glm5.3", requirements: { ...initialEndpointRequirements(), version: 1, provider: "openai" } } as never, catalog)).toBeUndefined();
  });

  it("drops the preset id when the model id or the provider is edited, like the Host does on save", () => {
    const v1 = { ...initialEndpointRequirements(), version: 1 as const, provider: template.provider };
    const fromTemplate = editEndpoint(blank(), { catalog_id: template.id, model: template.model, requirements: v1 } as never);
    expect(fromTemplate.catalog_id).toBe(template.id);
    // Same model typed again: nothing changes.
    expect(editEndpoint(fromTemplate, { model: template.model }).catalog_id).toBe(template.id);
    // Another model: the stale id goes with the edit.
    const retyped = editEndpoint(fromTemplate, { model: "custom-model" });
    expect(retyped.model).toBe("custom-model");
    expect(retyped.catalog_id).toBeNull();
    // Switching or clearing the provider with the model unchanged also drops it.
    expect(editEndpoint(fromTemplate, { requirements: { ...v1, provider: "another-provider" } }).catalog_id).toBeNull();
    expect(editEndpoint(fromTemplate, { requirements: { ...v1, provider: null } }).catalog_id).toBeNull();
    // Re-applying the same provider keeps it.
    expect(editEndpoint(fromTemplate, { requirements: { ...v1, provider: template.provider } }).catalog_id).toBe(template.id);
    // An explicit catalog_id in the patch still wins (template selection).
    expect(editEndpoint(retyped, { model: "another", catalog_id: template.id } as never).catalog_id).toBe(template.id);
    // Legacy (version 0) endpoints keep the id: the Host validates the pair.
    const legacy = editEndpoint(blank(), { catalog_id: template.id, model: template.model, requirements: { ...initialEndpointRequirements(), version: 0 } } as never);
    expect(editEndpoint(legacy, { model: "custom-model" }).catalog_id).toBe(template.id);
  });

  it("drops the preset id through editEndpointRequirements, the path the editor uses to switch to generic", () => {
    const v1 = { ...initialEndpointRequirements(), version: 1 as const, provider: template.provider };
    const fromTemplate = editEndpoint(blank(), { catalog_id: template.id, model: template.model, requirements: v1 } as never);
    expect(fromTemplate.catalog_id).toBe(template.id);
    // Editing an unrelated requirement keeps the id.
    expect(editEndpointRequirements(fromTemplate, { allowed_reasoning: ["low"] }).catalog_id).toBe(template.id);
    // Clearing the provider (the "generic" switch) drops it, like the Host does on save.
    const generic = editEndpointRequirements(fromTemplate, { provider: null });
    expect(generic.catalog_id).toBeNull();
    expect(generic.requirements.provider).toBeNull();
    // Switching to another provider drops it too; re-applying the same provider keeps it.
    expect(editEndpointRequirements(fromTemplate, { provider: "zhipu" }).catalog_id).toBeNull();
    expect(editEndpointRequirements(fromTemplate, { provider: template.provider }).catalog_id).toBe(template.id);
    // Legacy (version 0) endpoints keep the id; the Host validates the pair.
    const legacy = editEndpoint(blank(), { catalog_id: template.id, model: template.model, requirements: { ...initialEndpointRequirements(), version: 0 } } as never);
    expect(editEndpointRequirements(legacy, { provider: null }).catalog_id).toBe(template.id);
    // The preview no longer resolves a catalog model once the provider is cleared.
    expect(capabilityModelForDraft(generic, [template])).toBeUndefined();
  });

  it("resolves a legacy endpoint with an explicit provider and no preset id by provider plus model", () => {
    const v0Explicit = { ...endpoint, catalog_id: null, model: "glm-5.3", requirements: { version: 0, provider: "zhipu" } } as never;
    expect(endpointCatalogModel(v0Explicit, catalog)?.id).toBe("z-glm5.3");
    // The explicit provider wins over the preset id: the same v0 endpoint with
    // an id naming an OpenAI model still resolves the zhipu entry, and a model
    // the explicit provider does not list is a miss rather than the id's model.
    expect(endpointCatalogModel({ ...v0Explicit, catalog_id: template.id }, catalog)?.id).toBe("z-glm5.3");
    expect(endpointCatalogModel({ ...v0Explicit, catalog_id: template.id, model: "not-in-catalog" }, catalog)).toBeUndefined();
  });

  it("mirrors the host image extension admission", () => {
    expect(isImageFileName("photo.PNG")).toBe(true);
    expect(isImageFileName("shot.jpeg")).toBe(true);
    expect(isImageFileName("scan.webp")).toBe(true);
    expect(isImageFileName("anim.gif")).toBe(true);
    expect(isImageFileName("notes.txt")).toBe(false);
    expect(isImageFileName(undefined)).toBe(false);
  });
});

describe("endpoint chain helpers", () => {
  it("toggles an endpoint in and out of the chain", () => {
    expect(toggleEndpointInChain(["a", "b"], "c")).toEqual(["a", "b", "c"]);
    expect(toggleEndpointInChain(["a", "b", "c"], "b")).toEqual(["a", "c"]);
    expect(toggleEndpointInChain([], "a")).toEqual(["a"]);
  });

  it("moves chain entries and ignores invalid moves", () => {
    expect(moveEndpointInChain(["a", "b", "c"], 0, 2)).toEqual(["b", "c", "a"]);
    expect(moveEndpointInChain(["a", "b", "c"], 2, 0)).toEqual(["c", "a", "b"]);
    expect(moveEndpointInChain(["a", "b"], -1, 0)).toEqual(["a", "b"]);
    expect(moveEndpointInChain(["a", "b"], 0, 5)).toEqual(["a", "b"]);
    expect(moveEndpointInChain([], 0, 1)).toEqual([]);
  });

  it("caps the chain length at the host guard", () => {
    expect(MAX_ENDPOINT_CHAIN_LENGTH).toBe(20);
  });
});


describe("Agent route preferences are not shared endpoint settings", () => {
  const route = {
    ...endpoint, id: "backup", api_protocol: "openai-responses", model: template.model,
    requirements: { version: 1, provider: template.provider, field_sources: {} },
    reasoning_effort: "high", max_llm_input_tokens: 64000, max_llm_output_tokens: 32000,
  };
  const active = { model_endpoint_id: "primary", active_model_endpoint_id: "backup", reasoning_effort: "max" };
  const choice = (profile = {}) => endpointReasoningChoice(profile, route, [template]);

  it("does not borrow an effective scalar from a different or unidentified route", () => {
    for (const profile of [{ reasoning_effort: "low" }, { ...active, active_model_endpoint_id: "primary" }]) {
      expect(choice(profile)).toMatchObject({ value: "", source: "default", shared: "high", effective: "high" });
    }
    expect(choice(active)).toMatchObject({ value: "", effective: "max", shared: "high" });
    expect(choice({ endpoint_reasoning_efforts: { backup: "high" } })).toMatchObject({
      source: "fixed", value: "high", shared: "high", effective: "high",
    });
  });

  it("retains invalid pins for clearing, skipping each unsupported layer independently", () => {
    const stale = { endpoint_reasoning_efforts: { backup: "xhigh" } };
    const legacy = { reasoning_effort_override: "low" };
    expect(choice({ ...stale, ...legacy })).toMatchObject({
      source: "invalid", value: "xhigh", effective: "low", inherited: "low", shared: "high",
    });
    expect(choice(legacy)).toMatchObject({ source: "legacy", value: "", effective: "low" });
    expect(choice({ ...stale, reasoning_effort_override: "medium" })).toMatchObject({ effective: "high" });
    expect(choice({ ...legacy, endpoint_reasoning_efforts: { backup: "max" } })).toMatchObject({
      value: "max", effective: "max", source: "fixed", inherited: "low",
    });
  });

  it("never guesses a first level, or injects a v1 catalog default for a legacy route", () => {
    const empty = { ...route, reasoning_effort: null };
    expect(sharedReasoningLevel(empty, [template])).toBe("low");
    expect(sharedReasoningLevel({ ...empty, requirements: { ...route.requirements, version: 0 } }, [template])).toBe("");
    const subset = { ...empty, requirements: { ...route.requirements, allowed_reasoning: ["max", "high"] } };
    for (const catalog of [[], [template]]) {
      const saved = endpointReasoningChoice(undefined, subset, catalog);
      expect(saved.options).toEqual(["max", "high"]);
      expect(saved.effective).toBe("");
      expect(headerReasoning(undefined, "backup", 1, saved.effective, saved.options, saved.shared))
        .toEqual({ value: "", transient: false });
    }
    expect(sharedReasoningLevel({ ...route, reasoning_effort: "disabled" }, [])).toBe("none");
    expect(choice({ endpoint_reasoning_efforts: { backup: "disabled" } })).toMatchObject({ value: "none", effective: "none" });
  });

  it("restricts fixed Chat to none without hiding the same model’s Responses choices", () => {
    const model = { ...template, model: "gpt-6-sol", protocols: [...template.protocols,
      { ...template.protocols[0], protocol: "openai-compatible", fixed_effort: "none" }] };
    const chat = { ...route, model: model.model, api_protocol: "openai-compatible", reasoning_effort: "disabled" };
    const profile = { endpoint_reasoning_efforts: { backup: "high" }, reasoning_effort_override: "max" };
    expect(endpointReasoningChoice(profile, chat, [model])).toMatchObject({
      options: ["none"], value: "high", source: "invalid", shared: "none", effective: "none",
    });
    expect(endpointReasoningChoice(profile, { ...chat, api_protocol: "openai-responses" }, [model]))
      .toMatchObject({ options: model.efforts, source: "fixed", effective: "high" });
  });

  it("takes the active input cap from the Host, validates inactive caps, and never pins on blur", () => {
    const profile = { max_llm_input_tokens: 72000, endpoint_max_input_tokens: { backup: 199000 } };
    const window = endpointInputWindow(route, [template], profile);
    expect(window).toMatchObject({ min: 3000, max: 198000, effective: 64000, invalid: true, override: 199000 });
    expect(endpointInputWindow(route, [template], { ...profile, ...active }).effective).toBe(72000);
    expect(endpointInputWindow(route, [], profile).effective).toBe(199000);
    for (const raw of ["64000", "2999", "198001", "4.5", "bad"]) expect(endpointInputChange(raw, window)).toBeUndefined();
    expect(endpointInputChange("", window)).toBeNull();
    expect(endpointInputChange("198000", window)).toBe(198000);
    const inherited = endpointInputWindow(route, [template]);
    expect(endpointInputChange("", inherited)).toBeUndefined();
    expect(endpointInputChange("64000", inherited)).toBeUndefined();
  });
});

describe("Session reasoning selector", () => {
  it("uses declared endpoint levels before catalog levels", () => {
    const declared = { ...endpoint, requirements: { version: 1, allowed_reasoning: ["low", "high"], field_sources: {} } };
    const catalog = [{ id: "catalog", provider: "openai", model: "gpt-4.1", label: "GPT", base_url: "", efforts: ["minimal", "low", "high"], default_effort: "low", max_input_tokens: 100000, max_output_tokens: 10000, protocols: [] }];
    expect(sessionReasoningOptions(declared, catalog)).toEqual(["low", "high"]);
  });

  it("shows no selectable levels when model capability is unknown", () => {
    expect(sessionReasoningOptions(endpoint, [])).toEqual([]);
  });
});

describe("unified context window", () => {
  const windowModel: CatalogModel = {
    ...template,
    id: "fixture/window-cap",
    context_window: 128_000,
  };
  const windowDraft = applyEndpointTemplate(blank(), windowModel);

  it("flags configured windows beyond the documented model window", () => {
    expect(endpointContextWindowWarning(windowDraft, windowModel)).toBeNull();
    const oversized = editEndpoint(windowDraft, { max_llm_input_tokens: 120_000 });
    expect(oversized.max_llm_input_tokens + oversized.max_llm_output_tokens).toBe(140_000);
    expect(endpointContextWindowWarning(oversized, windowModel)).toEqual({ total: 140_000, known: 128_000 });
    expect(endpointContextWindowWarning(windowDraft, undefined)).toBeNull();
  });

  it("maps a unified window choice onto the input budget", () => {
    const applied = applyContextWindowChoice(windowDraft, 200_000);
    expect(applied.max_llm_input_tokens).toBe(180_000);
    expect(applied.max_llm_output_tokens).toBe(windowDraft.max_llm_output_tokens);
    const clamped = applyContextWindowChoice({ ...windowDraft, max_llm_output_tokens: 199_999 }, 200_000);
    expect(clamped.max_llm_input_tokens).toBe(1);
  });

  it("treats an oversized window as a warning instead of a capability failure", () => {
    const oversized = editEndpoint(windowDraft, { max_llm_input_tokens: 120_000 });
    expect(oversized.max_llm_input_tokens + oversized.max_llm_output_tokens).toBeGreaterThan(windowModel.context_window);
    expect(endpointCapabilityIssue(oversized, windowModel, providerSpecs)).toBeNull();
  });
});

describe("native compaction option", () => {
  const responses = () => ({ ...blank(), id: "one", api_protocol: "openai-responses" as const, api_key_configured: true });
  const observed = (supported: boolean): ModelEndpoint => ({
    ...responses(),
    native_compaction_observation: { identity: "openai-responses|gw|model", supported, reason: supported ? "compaction_item_observed" : "http_404" },
  });

  it("offers the option only after the endpoint demonstrated the capability", () => {
    expect(nativeCompactionSupported(undefined)).toBe(false);
    // Unknown (never probed) and remembered-unsupported endpoints show nothing.
    expect(nativeCompactionSupported({ ...responses() })).toBe(false);
    expect(nativeCompactionSupported(observed(false))).toBe(false);
    expect(nativeCompactionSupported(observed(true))).toBe(true);
    // The Host drops stale records; the protocol guard still holds on its own.
    expect(nativeCompactionSupported({ ...observed(true), api_protocol: "openai-compatible" })).toBe(false);
  });

  it("toggles only the preference and carries every other route field unchanged", () => {
    const current: ModelEndpoint = {
      ...observed(true),
      native_compaction: true,
      http_headers: { "X-Tenant": "****" },
      request_fields: { reasoning: "****" },
      allow_cross_origin_redirects: true,
    };
    const off = toggleEndpointNativeCompaction(current, false);
    expect(off.native_compaction).toBe(false);
    expect("api_key" in off).toBe(false);
    const { native_compaction: _preference, ...payload } = off;
    const { native_compaction: _current, native_compaction_observation: _observation, api_key_configured: _key, ...route } = current;
    expect(payload).toEqual(route);
    expect(toggleEndpointNativeCompaction(current, true).native_compaction).toBe(true);
  });

  it("defaults new and missing preferences to off even after a successful probe", () => {
    expect(nativeCompactionEnabled(undefined)).toBe(false);
    expect(nativeCompactionEnabled(observed(true))).toBe(false);
    expect(applyEndpointTemplate(blank(), template).native_compaction).toBe(false);
    expect(endpointDraftChanged(blank(), { ...blank(), native_compaction: false })).toBe(false);
    expect(endpointDraftChanged(blank(), { ...blank(), native_compaction: true })).toBe(true);
  });

  it.each([true, false])("keeps explicit native compaction %s across edits and templates", enabled => {
    const saved = { ...observed(true), native_compaction: enabled };
    expect(nativeCompactionEnabled(saved)).toBe(enabled);
    const edited = editEndpoint(saved, { name: "Renamed" });
    expect(edited.native_compaction).toBe(enabled);
    expect(applyEndpointTemplate(edited, template).native_compaction).toBe(enabled);
  });
});


describe("endpoint request mapping drafts", () => {
  it("retains gateway-specific levels as candidates without duplicating built-in ones", () => {
    const custom = endpointReasoningCandidates(undefined, ["none", "high", "deliberate"]);
    expect(custom.filter(level => level === "none")).toHaveLength(1);
    expect(custom).toContain("deliberate");
    expect(endpointReasoningCandidates(["low", "high"], ["deliberate"])).toEqual(["low", "high"]);
  });
  it("accepts a literal object or a blank field without swallowing malformed edits", () => {
    const mapping = { reasoning_by_effort: { none: {}, high: { thinking: { type: "enabled" } } } };
    expect(parseEndpointWire(JSON.stringify(mapping))).toEqual({ value: mapping, valid: true });
    expect(parseEndpointWire("  ")).toEqual({ value: null, valid: true });
    for (const invalid of ["[1]", "null", "{", JSON.stringify({ long: "x".repeat(8192) })]) {
      expect(parseEndpointWire(invalid)).toEqual({ value: null, valid: false });
    }
    const draft = { ...endpoint, requirements: { version: 1, field_sources: {}, wire: mapping } };
    expect(endpointDraftChanged(draft, structuredClone(draft))).toBe(false);
    expect(endpointDraftChanged(draft, { ...draft, requirements: { ...draft.requirements, wire: null } })).toBe(true);
  });
});


describe("new endpoint reasoning", () => {
  it("uses only catalog evidence for the current provider, model and protocol", () => {
    const model = { ...template, protocols: [...template.protocols,
      { ...template.protocols[0], protocol: "openai-compatible", fixed_effort: "none" }] };
    const known = resetCreationReasoning(applyEndpointTemplate(blank(), model), [model]);
    expect(known.reasoning_effort).toBe("low");
    expect(known.requirements?.allowed_reasoning).toEqual(template.efforts);
    const fixed = resetCreationReasoning(changeEndpointProtocol(known, "openai-compatible", model), [model]);
    expect(fixed.reasoning_effort).toBe("none");
    expect(fixed.requirements?.allowed_reasoning).toEqual(["none"]);
    const manual = resetCreationReasoning(editEndpoint(known, { model: "fixture-model-extra" }), [model]);
    expect(manual.reasoning_effort).toBeNull();
    expect(manual.requirements?.allowed_reasoning).toBeUndefined();
    expect(manual.requirements?.provider).toBe(template.provider);
    expect(resetCreationReasoning(editEndpoint(manual, { model: template.model }), [model]).reasoning_effort).toBe("low");
    expect(resetCreationReasoning({ ...known, requirements: initialEndpointRequirements() }, [model]).reasoning_effort).toBeNull();
    expect(resetCreationReasoning(changeEndpointProtocol(known, "anthropic"), [model]).reasoning_effort).toBeNull();
  });
  it("does not validate a missing new daily against an excluded fallback, but keeps edit and explicit checks", () => {
    const model = { ...template, middle_default: true };
    const draft = editEndpointRequirements(resetCreationReasoning(applyEndpointTemplate(blank(), model), [model]),
      { allowed_reasoning: ["high", "max"] });
    expect(endpointCapabilityIssue(draft, model, providerSpecs, "create")).toBeNull();
    expect(endpointCapabilityIssue(draft, model, providerSpecs)?.code).toBe("daily_not_allowed");
    expect(endpointCapabilityIssue({ ...draft, reasoning_effort: "low" }, model, providerSpecs, "create")?.code).toBe("daily_not_allowed");
    expect(endpointCapabilityIssue({ ...draft, reasoning_effort: "max" }, model, providerSpecs, "create")).toBeNull();
  });
  it("never labels the Host middle fallback as official or substitutes the highest", () => {
    const fallback = { ...template, middle_default: true };
    expect(creationReasoning(fallback, "openai-responses")).toEqual({ levels: template.efforts, daily: null });
    expect(creationReasoning({ ...template, default_effort: "max" }, "openai-responses").daily).toBe("max");
    expect(creationReasoning({ ...fallback, efforts: ["high"], protocols: [
      { ...template.protocols[0], reasoning_adapter: "fixed" },
    ] }, "openai-responses").daily).toBe("high");
  });
});
