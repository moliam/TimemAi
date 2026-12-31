import { describe, expect, it } from "vitest";
import {
  editorDailyDefault, editorPolicyDraft, editEndpoint, endpointCapabilityIssue,
  initialEndpointRequirements, type CatalogModel, type ModelEndpoint,
} from "../src/model_endpoints";

const model: CatalogModel = {
  id: "fixture/example", provider: "fixture", model: "example", revision: 1,
  label: "Example", base_url: "https://example.test/v1", efforts: ["low", "none", "high"],
  default_effort: "high", middle_default: true, min_input: 3000, max_input: 100000,
  min_output: 512, max_output: 20000, context_window: 120000,
  protocols: [{ protocol: "openai-responses", disabled_reason: null, function_calling: "supported",
    fixed_effort: null, fixed_reason: null }],
};
const legacy: ModelEndpoint = {
  id: "saved", name: "Saved", catalog_id: model.id, model: model.model,
  api_protocol: "openai-responses", response_protocol: "xml", base_url: model.base_url,
  max_llm_input_tokens: 90000, max_llm_output_tokens: 20000, stream: true,
  function_calling: true, api_key_configured: false, private_ca_configured: false,
  http_headers: {}, request_fields: {}, allow_cross_origin_redirects: false,
  reasoning_effort: null, requirements: { version: 0, field_sources: {}, allowed_reasoning: ["low"] },
};

describe("shared endpoint daily policy", () => {
  it("keeps legacy null unspecified even when the matched catalog default is excluded", () => {
    const draft = { ...legacy, requirements: initialEndpointRequirements(legacy, [model]) };
    const renamed = editEndpoint(draft, { name: "Renamed" });
    expect(renamed.requirements?.version).toBe(0);
    expect(editorDailyDefault(renamed, model)).toBeNull();
    expect(endpointCapabilityIssue(renamed, model)).toBeNull();
    const changed = editorPolicyDraft(renamed);
    expect(legacy.requirements?.version).toBe(0);
    expect(editorDailyDefault(changed, model)).toBe("high");
    expect(endpointCapabilityIssue(changed, model)).toEqual({ code: "daily_not_allowed" });
    expect(endpointCapabilityIssue(editEndpoint(changed, { reasoning_effort: "low" }), model)).toBeNull();
  });

  it.each(["disabled", "none"])("accepts %s as off for a fixed protocol without changing the stored value", (level) => {
    const fixed = { ...model, protocols: [{ ...model.protocols[0], fixed_effort: "none" }] };
    const draft = { ...legacy, reasoning_effort: level, requirements: {
      version: 1, provider: model.provider, allowed_reasoning: ["none"], field_sources: {},
    } };
    expect(endpointCapabilityIssue(draft, fixed)).toBeNull();
    expect(editEndpoint(draft, { name: "Other" }).reasoning_effort).toBe(level);
    expect(editorDailyDefault(draft, undefined)).toBeNull();
  });
});
