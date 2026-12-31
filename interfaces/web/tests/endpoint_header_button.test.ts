import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { zh as zhCatalog } from "../src/i18n/strings.zh";
import { en as enCatalog } from "../src/i18n/strings.en";

const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
const insightsSource = readFileSync(
  new URL("../src/session_insights.tsx", import.meta.url),
  "utf8",
);
const styles = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");

describe("header endpoint selector", () => {
  it("keeps the host-confirmed failover endpoint after the turn settles", () => {
    expect(source).toMatch(/activeSession\?\.runtime_profile\?\.active_model_endpoint_id\s+\?\? activeSession\?\.runtime_profile\?\.model_endpoint_id/);
    expect(source).not.toMatch(/activeSession\?\.state === "working"\s+\? activeSession\.runtime_profile\?\.active_model_endpoint_id/);
  });

  it("session list hover shows the failover endpoint, not the first-priority selection", () => {
    // User report: after the chain fell from the first endpoint to the second,
    // hovering the Session row still named the first one once the turn ended.
    // The list must resolve the endpoint the same way as the header: the
    // Host-confirmed active id first, the selected id only as a fallback.
    expect(source).toMatch(/const sessionActiveEndpointId =\s+session\.runtime_profile\?\.active_model_endpoint_id\s*\?\?\s*session\.runtime_profile\?\.model_endpoint_id;/);
    expect(source).not.toMatch(/session\.state === "working"\s*\?\s*session\.runtime_profile\?\.active_model_endpoint_id/);
  });

  it("replaces the context meter with Session Insights and puts MCP beside Timer", () => {
    expect(source).not.toContain('className="header-context-meter"');
    expect(source).toContain("<SessionInsights");
    expect(source).toContain("session_resource_usage_query");
    expect(insightsSource).toContain('className={`session-insights-chip${open ? " open" : ""}`}');
    expect(insightsSource).toContain('className="session-insights-panel"');
    expect(insightsSource).toContain('className="session-insights-head"');
    const actions = source.slice(source.indexOf('<div className="header-actions">'), source.indexOf('</header>'));
    expect(actions.indexOf('ref={mcpButtonRef}')).toBeGreaterThan(0);
    expect(actions.indexOf('ref={mcpButtonRef}')).toBeLessThan(actions.indexOf('ref={timersButtonRef}'));
  });

  it("renders model, context donut, and reasoning in one collapsible control", () => {
    expect(source).toContain(
      'className={`header-model header-model-control${open ? " selected" : ""}`}',
    );
    expect(source).toContain('className="header-model-control-name"');
    expect(source).toContain("<ContextDonut ratio={ratio} size={15} composition={contextComposition} />");
    expect(source).toContain('className="header-model-control-reasoning"');
    expect(source).toContain('className="header-model-popover"');
    expect(source).toContain('className="header-model-popover-context"');
    // A bound Session writes the active endpoint's own selection: the
    // session-wide choice is shadowed by that override on the Host.
    expect(source).toContain('type: "session_endpoint_reasoning_effort_update"');
    expect(source).toMatch(/type: "session_endpoint_reasoning_effort_update",\s+session_id: activeSession.session_id,\s+endpoint_id: activeEndpointId,/);
    expect(source).toContain("const headerProfile = activeSession?.runtime_profile;");
    expect(source).toContain("savedReasoningLevel(headerProfile, activeEndpointId, headerModelEndpoint, headerCatalog)");
    expect(source).toContain("reasoningValue={reasoningChip.value}");
    expect(source).toContain("reasoningTransient={reasoningChip.transient}");
    expect(source).toContain('key: "TIMEM_REASONING_EFFORT"');
    expect(source).toContain('type: "session_endpoint_max_input_tokens_update"');
    expect(source).toContain('key: "TIMEM_MAX_LLM_INPUT"');
    expect(source).toContain('t("modelService.reasoningUnavailable")');
    expect(source).toContain("aria-expanded={open}");
    // A compression click must lock both actions immediately, not only after
    // the Host's requested notice arrives.
    expect(source).toContain("const compressing = compressPending || compactRequested;");
    expect(source).toContain("disabled={compressing}");
    expect(source).toContain("setCompactRequested(true)");
    expect(source).toContain('aria-busy={compressing}');
  });

  it("edits the saved endpoint preference in both pickers, separately from the live pill", () => {
    expect(source.match(/<ReasoningPicker\s/g)).toHaveLength(2);
    expect(source).toContain('choice={reasoningChoice}');
    expect(source).toContain('choice={endpointReasoningChoice(session?.runtime_profile, endpoint, catalog)}');
    expect(source).toContain('const reasoningValue = sharedReasoningLevel(endpoint, catalog)');
    const picker = source.slice(source.indexOf("function ReasoningPicker("), source.indexOf("function HeaderModelControl("));
    expect(picker).toContain('<option value="">{follow}</option>');
    expect(picker).toContain('<option disabled value={value}>');
    expect(picker).toContain('onChange={(event) => onChange(event.target.value)}');
    expect(picker).not.toContain("selectedReasoning");
    for (const strings of [enCatalog, zhCatalog]) {
      expect(strings.modelService.effortPin).not.toBe(strings.modelService.effortFollow);
      expect(strings.modelService.effortCurrent).toContain("{level}");
      expect(strings.modelService.effortAgent).toContain("Agent");
    }
  });

  it("resets input drafts when the active Agent or endpoint changes and skips unchanged blur", () => {
    expect(source).toContain('const draftOwner = `${session?.session_id}:${endpoint?.id}:');
    expect(source).toContain('if (!open || switched)');
    expect(source).toContain('endpointInputChange(input.value, inputWindow)');
    expect(source).toContain('if (change !== undefined) onMaxInputCommit(endpoint.id, change)');
  });

  it("guards context apply against duplicate in-flight submissions", () => {
    expect(source).toContain("appliedContextValueRef");
    expect(source).toContain("draftValue !== appliedContextValueRef.current");
  });

  it("applies socket backpressure before sending commands", () => {
    expect(source).toContain("MAX_SOCKET_BUFFERED_BYTES");
    expect(source).toContain("bufferedAmount > MAX_SOCKET_BUFFERED_BYTES");
  });

  it("reports a failed context clear instead of silently dropping it", () => {
    expect(source).toContain('"Context clear failed"');
    expect(source).toContain('const accepted = sendCommand({');
    expect(source).toContain('type: "session_clear_context"');
  });

  it("samples resources less often while Session Insights is collapsed", () => {
    expect(insightsSource).toContain("const RESOURCE_SAMPLE_IDLE_INTERVAL_MS = 10000;");
    expect(insightsSource).toContain("open || pinned");
    expect(insightsSource).toContain("RESOURCE_SAMPLE_INTERVAL_MS");
    expect(insightsSource).toContain("RESOURCE_SAMPLE_IDLE_INTERVAL_MS");
    expect(insightsSource).toContain('document.visibilityState !== "hidden"');
  });

  it("shows the current endpoint name in the collapsed control tooltip", () => {
    expect(source).toContain("const endpointName = endpointLabel.trim();");
    expect(source).toContain('endpointName !== collapsedName ? endpointName : ""');
    expect(source).toContain("title={controlTitle}");
    expect(source).toContain("aria-label={controlTitle}");
  });

  it("moves the ctx readout into the model control instead of header actions", () => {
    expect(source).not.toContain("<HeaderContextControl");
    expect(source).toContain("header-model-popover-context");
    expect(source).toContain("ContextDonut");
  });

  it("shows numbers beside every token-flow bar in Session Insights", () => {
    expect(insightsSource).toContain('className="session-insight-flow-number"');
    expect(insightsSource).toContain("formatTokensCoarse(value)");
    expect(insightsSource).toContain("session-insight-flow-bar ${tone}");
    expect(insightsSource).not.toContain('`cache: ${cacheHitPercent.toFixed(1)}%, in:');
    expect(source).toContain("Context usage ${ratio}%");
    expect(styles).not.toContain(".header-cache-rate {");
    expect(styles).toContain('.header-cache-token { display: inline-flex; align-items: center; gap: 1px; }');
  });

  it("uses a compact tinted surface coordinated with the donut and reasoning pill", () => {
    expect(styles).toContain(
      ".header-context-actions { align-self: center; border-left: 1px solid #2a3944; padding-left: 12px; margin-left: 2px; height: 34px; }",
    );
    expect(styles).toContain(
      ':root[data-theme="light"] .header-context-actions { border-left-color: #ccd9dd; }',
    );
    expect(styles).toContain(".header-context { min-height: 34px; }");
    expect(styles).toMatch(
      /\.header-session-cluster \.header-model \{[\s\S]*height: 30px;[\s\S]*border: 1px solid #2a4742;[\s\S]*border-radius: 7px;[\s\S]*background: linear-gradient\(180deg, #1a312d 0%, #142725 100%\);[\s\S]*color: #d3e4de;[\s\S]*font-size: 11px;/,
    );
    expect(styles).toMatch(
      /:root\[data-theme="light"\] \.header-session-cluster \.header-model \{[\s\S]*border: 1px solid #b9d2c9;[\s\S]*background: linear-gradient\(180deg, #f4fbf8 0%, #e9f5f0 100%\);[\s\S]*color: #295247;/,
    );
    expect(styles).toContain(".header-model-control-chevron { opacity: .6;");
    expect(styles).toContain(".context-donut-value { stroke: #7cd8c2;");
  });
  it("moves the current session name out of the header and into the collapsed sidebar", () => {
    expect(source).not.toMatch(/<strong\s+title=\{activeSession\?\.display_name/);
    expect(source).toMatch(/className="collapsed-session-card"\s+title=\{activeSession\?\.display_name \?\? t\("sessions.noSession"\)\}/);
    expect(styles).toContain(
      '.sidebar.collapsed > :not(.collapsed-brand, .collapsed-session-card, .sidebar-footer)',
    );
    expect(styles).toMatch(
      /\.collapsed-session-card \{[\s\S]*min-height: 92px;[\s\S]*border: 0;[\s\S]*background: linear-gradient\(180deg, #17372f[\s\S]*box-shadow:/,
    );
    expect(styles).toMatch(
      /\.collapsed-session-card span \{[\s\S]*text-overflow: ellipsis;[\s\S]*transform: translate\(-50%, -50%\) rotate\(90deg\);/,
    );
    expect(styles).not.toContain("writing-mode: vertical-rl");
    expect(styles).toMatch(
      /@media \(width < 1051px\) \{[\s\S]*\.collapsed-brand,[\s\S]*\.collapsed-session-card,[\s\S]*display: none;/,
    );
  });

});

it("keeps editor checkboxes compact instead of styled as text inputs", () => {
  expect(styles).toContain('.endpoint-transport-toggle > span { display: flex; align-items: center; gap: 7px; }');
  expect(styles).toContain('.endpoint-transport-toggle input { width: 14px; height: 14px; margin: 0; accent-color: var(--selection-accent); }');
  // Every selected control inside the endpoint editor shares one accent.
  const accents = [...styles.matchAll(/\.endpoint-(?:api-protocol \.endpoint-stream-toggle|transport-toggle|reasoning-adaptive|share-options) input \{[^}]*accent-color: ([^;]+);/g)].map((m) => m[1]);
  expect(accents.length).toBeGreaterThanOrEqual(4);
  expect(new Set(accents)).toEqual(new Set(["var(--selection-accent)"]));
  expect(styles).toContain('.endpoint-reasoning-chip input:checked + span { color: var(--selection-text); border-color: var(--selection-border); background: var(--selection-surface); }');
  const bareTextInputRules =
    styles.match(/\.endpoint-editor-grid input(?!:not)/g) ?? [];
  expect(bareTextInputRules).toEqual([]);
});

it("explains the redirect impact in plain language for both toggle states", () => {
  expect(source).toContain('endpoints.redirectImpact');
  expect(source).toMatch(/draft\.allow_cross_origin_redirects[\s\S]*endpoint-redirect-impact on/);
  expect(styles).toContain('.endpoint-redirect-impact.on { color: #d4b25f; font-weight: 700; }');
});

it("orders basic endpoint fields before optional transport settings", () => {
  const editor = source.slice(source.indexOf('<div className="endpoint-editor-grid">'));
  const fields = ['value={draft.name}', 'value={draft.model}', 'value={draft.base_url}', 'value={apiKey}', 'value={draft.api_protocol}', 'value={draft.max_llm_input_tokens}', 'checked={draft.allow_cross_origin_redirects}'];
  const positions = fields.map((field) => editor.indexOf(field));
  expect(positions.every((position) => position >= 0)).toBe(true);
  expect(positions).toEqual([...positions].sort((a, b) => a - b));
});

it("uses direct numeric entry without one-token budget steppers", () => {
  expect(source.match(/className="endpoint-token-budget" type="number" inputMode="numeric"/g)).toHaveLength(2);
  expect(styles).toContain(".endpoint-token-budget { appearance: textfield;");
  expect(styles).toContain(".endpoint-token-budget::-webkit-inner-spin-button,");
  expect(styles).toContain(".endpoint-token-budget::-webkit-outer-spin-button { -webkit-appearance: none;");
});


it("groups reasoning controls with accessible chips and a compact policy row", () => {
  const panel = source.slice(source.indexOf('<section className="wide endpoint-reasoning-panel"'), source.indexOf('{catalogInvalid &&'));
  expect(panel).toContain('aria-label={t("endpoints.reasoningSettings")}');
  expect(panel).toContain('<legend className="endpoint-reasoning-legend">{t("endpoints.allowedReasoning")}</legend>');
  expect(panel).toContain('className="endpoint-reasoning-chip"');
  expect(panel).toContain('type="checkbox"');
  expect(panel).toContain('aria-pressed={selectedTemplate');
  expect(panel).toContain(': allowed == null}');
  expect(panel).toContain('className="endpoint-reasoning-policy"');
  expect(panel).toContain('className="endpoint-reasoning-adaptive"');
  expect(panel).not.toContain('adaptiveReasoningHint');
  expect(styles).toContain('.endpoint-reasoning-chip input:focus-visible + span');
  expect(styles).toContain(':root[data-theme="light"] .endpoint-reasoning-chip input:checked + span');
  expect(styles).toContain('.endpoint-reasoning-policy { min-width: 0; display: grid; grid-template-columns: minmax(0, 1fr) max-content;');
  expect(styles).toMatch(/@media \(max-width: 600px\) \{[\s\S]*\.endpoint-reasoning-policy \{ grid-template-columns: minmax\(0, 1fr\)/);
});

it("renders localized capability and save feedback instead of internal reason strings", () => {
  expect(source).toContain('endpointCapabilityIssue(draft, selectedModel, providers, creation ? "create" : "edit")');
  expect(source).toContain("endpointCapabilityIssueMessage(capabilityIssue)");
  expect(source).toContain("endpointSaveErrorMessage(event.error)");
  expect(source).not.toContain("selectedProtocol?.disabled_reason ?? selectedProtocol?.fixed_reason");
  expect(source).not.toContain('<small className="endpoint-constraint-note">{selectedProtocol.fixed_reason}</small>');
  expect(source).toContain("dailyReasoningOptions.map");
});

it("renders localized import diagnostics and command failures instead of raw Host details", () => {
  expect(source).toContain("endpointImportIssueMessage(issue)");
  expect(source).not.toContain("<li key={issue}>{issue}</li>");
  expect(source).toContain('endpointImportCommandErrorMessage("scan", event.error)');
  expect(source).toContain('endpointImportCommandErrorMessage("apply", event.error)');
  expect(source).not.toMatch(/model_endpoint_import_[a-z_]+.*event\.error/);
});

it("uses a template-specific restore action without overstating unknown capabilities", () => {
  expect(zhCatalog.endpoints.restoreTemplateDefault).toBe("恢复模板推理档位");
  expect(enCatalog.endpoints.restoreTemplateDefault).toBe("Restore template reasoning levels");
  expect(source).toContain('? "endpoints.restoreTemplateDefault"');
  expect(source).toContain('restoreEndpointTemplateReasoning(current, selectedTemplate)');
  expect(source).toContain(': selectedModel');
  expect(source).toContain('? "endpoints.modelReasoningRange"');
  expect(source).toContain(': "endpoints.unknownCapabilities"');
  expect(source).not.toContain('endpoints.unknownReasoningRangeHint');
});


it("keeps explicit save and cancel actions above editable fields in a sticky bar", () => {
  const start = source.indexOf('<div className="endpoint-editor-topbar">');
  const end = source.indexOf('<label className="endpoint-catalog-picker">', start);
  const topbar = source.slice(start, end);
  expect(topbar).toContain('onClick={onClose}');
  expect(topbar).toContain('t("common.cancel")');
  expect(topbar).toContain('disabled={saveDisabled}');
  expect(source).toContain('const hasChanges = endpointDraftChanged(initialDraftRef.current, endpointDraft)');
  expect(source).toMatch(/const saveDisabled =\s*!hasChanges \|\|/);
  expect(topbar).toContain('onClick={save}');
  expect(topbar).toContain('t("endpoints.saveEndpoint")');
  expect(topbar).not.toContain('endpoints.saveRequiredHint');
  expect(source.match(/className="endpoint-editor-buttons"/g)).toHaveLength(1);
  expect(styles).toContain('.endpoint-editor-topbar { position: sticky; top: 0;');
  expect(styles).toContain('.endpoint-editor-buttons .primary:disabled {');
  expect(styles).toContain(':root[data-theme="light"] .endpoint-editor-buttons .primary:disabled {');
});


it("keeps endpoint setup concise without introductory or template-help copy", () => {
  expect(source).not.toContain('t("endpoints.builderIntro")');
  expect(source).not.toContain('t("endpoints.templateHint")');
  expect(source).not.toContain('t("endpoints.saveRequiredHint")');
  expect(source).toContain('className="endpoint-catalog-picker"');
});


it("keeps normal and adaptive reasoning controls together on one compact row", () => {
  const panel = source.slice(source.indexOf('<section className="wide endpoint-reasoning-panel"'), source.indexOf('{catalogInvalid &&'));
  const policy = panel.slice(panel.indexOf('<div className="endpoint-reasoning-policy">'), panel.indexOf('</div>', panel.indexOf('<div className="endpoint-reasoning-policy">')));
  expect(panel.indexOf('endpoint-reasoning-config')).toBeLessThan(panel.indexOf('endpoint-reasoning-policy'));
  expect(policy).toContain('endpoint-reasoning-daily');
  expect(policy).toContain('endpoint-reasoning-adaptive');
  expect(policy).toContain('endpoints.dailyReasoningLevel');
  expect(policy).toContain('endpoints.adaptiveReasoning');
  expect(policy).not.toContain('endpoints.adaptiveReasoningHint');
  expect(panel).toContain('<summary><strong>{t("endpoints.configureReasoningClick")}</strong>');
  expect(panel).not.toContain('endpoint-reasoning-heading');
});


it("prefixes template display names with the provider without changing option identities", () => {
  expect(source).toContain('<option key={m.id} value={m.id}>{providerLabels[m.provider] ?? m.provider}: {m.label}</option>');
});


it("shows a top-right check only for selected reasoning chips", () => {
  expect(source).toContain('<Check className="endpoint-reasoning-check" size={11} strokeWidth={3} aria-hidden="true" />');
  expect(styles).toContain('.endpoint-reasoning-check { position: absolute; top: 2px; right: 2px; visibility: hidden;');
  expect(styles).toContain('.endpoint-reasoning-chip input:checked + span .endpoint-reasoning-check { visibility: visible; }');
});


it("keeps endpoint share and edit actions together on the right", () => {
  const row = source.slice(source.indexOf('className={`endpoint-settings-row'), source.indexOf('</div>\n            );', source.indexOf('className={`endpoint-settings-row')));
  expect(row).toContain('className="endpoint-settings-actions"');
  expect(row).toContain('endpoint-share-export');
  expect(row).toContain('endpoint-settings-edit');
  expect(row).toContain('<Pencil size={14} /> {t("common.edit")}');
  expect(row).not.toContain('<Pencil size={14} /> {t("endpoints.editEndpoint")}');
  expect(row.indexOf('endpoint-share-export')).toBeLessThan(row.indexOf('endpoint-settings-edit'));
  expect(styles).toContain('.endpoint-settings-row { min-width: 0; display: grid; grid-template-columns: minmax(0, 1fr) auto;');
  expect(styles).toContain('.endpoint-settings-actions { display: flex; align-items: center; justify-content: flex-end;');
});

it("opens endpoint sharing as a separate top-level dialog instead of inline settings content", () => {
  const panel = readFileSync(new URL("../src/endpoint_share.tsx", import.meta.url), "utf8");
  expect(panel).toContain("createPortal(");
  expect(panel).toContain("document.body");
  expect(panel).toContain('className="endpoint-share-backdrop"');
  expect(panel).toContain('role="dialog"');
  expect(source).toContain("<EndpointSharePanel");
  expect(styles).toContain(".endpoint-share-backdrop { position: fixed; z-index: 70;");
  expect(styles).not.toContain(".endpoint-share-panel { border: 1px solid");
});

it("presents endpoint sharing without exposing its encoding format", () => {
  const zh = readFileSync(new URL("../src/i18n/strings.zh.ts", import.meta.url), "utf8");
  const en = readFileSync(new URL("../src/i18n/strings.en.ts", import.meta.url), "utf8");
  const panel = readFileSync(new URL("../src/endpoint_share.tsx", import.meta.url), "utf8");
  expect(zh).toContain('shareExport: "分享"');
  expect(zh).toContain('shareGenerate: "分享"');
  expect(en).toContain('shareExport: "Share"');
  expect(en).toContain('shareGenerate: "Share"');
  const zhShareCopy = ["shareExport", "shareImport", "shareString", "shareGenerate", "shareInvalidBase64", "shareTooLarge"]
    .map((key) => (zhCatalog.endpoints as Record<string, string>)[key])
    .join(" ");
  const enShareCopy = ["shareExport", "shareImport", "shareString", "shareGenerate", "shareInvalidBase64", "shareTooLarge"]
    .map((key) => (enCatalog.endpoints as Record<string, string>)[key])
    .join(" ");
  expect(zhShareCopy).not.toMatch(/Base64/i);
  expect(enShareCopy).not.toMatch(/Base64/i);
  expect(panel).not.toMatch(/Base64 string|Base64 字符串/);
});


it("allows endpoint selection while a request is working and explains the request boundary", () => {
  const panelStart = source.indexOf("function ModelEndpointPanel");
  const panelEnd = source.indexOf("function ModelEndpointEditor", panelStart);
  const panel = source.slice(panelStart, panelEnd);
  const applyStart = source.indexOf("onApply={(endpointIds) => {");
  const applyEnd = source.indexOf("}}", applyStart);
  const apply = source.slice(applyStart, applyEnd);
  expect(panel).toContain("disabled={!session}");
  expect(panel).not.toContain('disabled={!session || session.state === "working"}');
  expect(apply).toContain("if (!activeSession) return false;");
  expect(apply).toContain('type: "model_endpoint_chain_apply"');
  expect(apply).not.toContain('activeSession.state === "working"');
  expect(zhCatalog.endpoints.workingNote).toContain("下一次请求生效");
  expect(enCatalog.endpoints.workingNote).toContain("next request");
});


it("keeps resident instruction files host-authoritative with full-path tooltips", () => {
  expect(source).toContain("header-model-popover-files-row");
  expect(source).toContain('className="header-model-popover-files"');
  expect(source).toContain('className="header-model-popover-file"');
  // Long filenames ellipsize while the full path stays available on hover.
  expect(source).toContain("title={file.path}");
  expect(source).toContain(
    "title={workInstruction?.session_work_file || session?.current_dir}",
  );
  expect(source).toContain("header-model-popover-file-name");
  expect(styles).toContain(".header-model-popover-file-name");
  // Resident rows expose the file size and the 4-bytes-per-token estimate.
  expect(source).toContain("header-model-popover-file-body");
  expect(source).toContain("ResidentFileMeta");
  expect(source).toContain("session_work_file_size_bytes");
  expect(source).toContain("sizeBytes={file.size_bytes}");
  expect(source).toContain("estimateTokensFromBytes");
  expect(styles).toContain(".header-model-popover-file-meta");
  expect(styles).toContain("text-overflow: ellipsis; white-space: nowrap; color: #c3d6d1");
  expect(styles).toContain(".header-model-popover-files { min-width: 0; display: grid; gap: 3px; max-height: 132px; overflow-y: auto; }");
  // Timem.md is always resident and never user-toggleable.
  expect(source).toContain('<span className="header-model-popover-file-name">Timem.md</span>');
  expect(source).toContain('t("headerModel.workInstructionsAlways")');
  // The Host projection stays authoritative; pending toggles only disable input.
  expect(source).toContain("checked={file.selected}");
  expect(source).toContain("pendingWorkInstructionToggles.has(file.path)");
  expect(source).toContain("const toggleWorkInstructionFile");
  expect(source).toContain('type: "session_work_instruction_refresh"');
  expect(source).toContain('type: "session_work_instruction_selection_update"');
  expect(source).toContain("onWorkInstructionRefresh?.()");
});

it("ships resident instruction i18n keys and source tags for both locales", () => {
  for (const catalog of [zhCatalog, enCatalog]) {
    expect(catalog.headerModel.workInstructions).toBeTruthy();
    expect(catalog.headerModel.workInstructionsHint).toBeTruthy();
    expect(catalog.headerModel.workInstructionsAlways).toBeTruthy();
    expect(catalog.headerModel.workInstructionsProject).toBeTruthy();
    expect(catalog.headerModel.workInstructionsGlobal).toBeTruthy();
    expect(catalog.headerModel.workInstructionsEmpty).toBeTruthy();
    expect(catalog.headerModel.workInstructionsLoading).toBeTruthy();
    expect(catalog.headerModel.workInstructionMeta).toContain("{size}");
    expect(catalog.headerModel.workInstructionMeta).toContain("{tokens}");
  }
  expect(zhCatalog.headerModel.workInstructions).toContain("常驻");
  expect(enCatalog.headerModel.workInstructions).toContain("Resident");
});

it("marks unchecked reasoning chips as disabled and reports the enabled count", () => {
  const panel = source.slice(source.indexOf('<fieldset className="endpoint-allowed-reasoning">'), source.indexOf('<button\n              className="endpoint-reasoning-default"'));
  // The count line sits between the legend and the chips so the reader sees how
  // many of the listed levels the session selector will actually accept.
  expect(panel.indexOf('data-testid="endpoint-reasoning-count"')).toBeGreaterThan(panel.indexOf("endpoint-reasoning-legend"));
  expect(panel.indexOf('data-testid="endpoint-reasoning-count"')).toBeLessThan(panel.indexOf('className="endpoint-reasoning-levels"'));
  expect(panel).toContain('t("endpoints.enabledReasoningCount", { enabled: displayedAllowed.length, total: reasoningLevelCandidates.length })');
  expect(panel).toContain("reasoningLevelCandidates.map(level => {");
  expect(panel).toContain('const levelEnabled = displayedAllowed.includes(level);');
  expect(panel).toContain('data-enabled={levelEnabled ? "true" : "false"}');
  expect(panel).toContain('title={levelEnabled ? undefined : t("endpoints.reasoningLevelDisabled")}');
  expect(panel).toContain('{!levelEnabled && <em className="endpoint-reasoning-chip-state">');
  // Candidate values (including deployment-defined levels) are covered in model_endpoints.test.ts.
  // Unchecked chips remain clickable (the toggle is how a level gets enabled).
  expect(panel).toContain("onChange={e =>\n                updateAllowedReasoning(level, e.target.checked)");
  expect(styles).toContain('.endpoint-reasoning-chip[data-enabled="false"] span {');
  expect(styles).toContain('.endpoint-reasoning-chip[data-enabled="false"] .endpoint-reasoning-check { display: none; }');
  expect(styles).toContain(':root[data-theme="light"] .endpoint-reasoning-chip[data-enabled="false"] span {');
  expect(styles).toContain('.endpoint-reasoning-chip-state {');
  expect(styles).toContain(':root[data-theme="light"] .endpoint-reasoning-chip-state {');
  for (const catalog of [zhCatalog, enCatalog]) {
    expect(catalog.endpoints.enabledReasoningCount).toContain("{enabled}");
    expect(catalog.endpoints.enabledReasoningCount).toContain("{total}");
    expect(catalog.endpoints.reasoningLevelDisabled).toBeTruthy();
    expect(catalog.endpoints.reasoningCountHint).toBeTruthy();
  }
});

describe("header model popover context block", () => {
  it("merges context length and usage into one block with a thinking-chain switch", () => {
    // User request: one 「上下文」 block instead of two rows, plus a per-Agent
    // 「加入思考链」 checkbox whose explicit choice outlives a restore.
    expect(source).toContain(
      'className="header-model-popover-row header-model-popover-context-block"',
    );
    expect(source).toContain(
      '<span className="header-model-popover-label">{t("headerModel.context")}</span>',
    );
    expect(source).not.toContain('{t("headerModel.contextLength")}</span>');
    expect(source).not.toContain('{t("headerModel.contextManagement")}</span>');
    expect(source).toContain('aria-label={t("headerModel.contextLength")}');
    expect(source).toContain('aria-label={t("headerModel.includeReasoning")}');
    expect(source).toContain(
      "onChange={(event) => onIncludeReasoningChange(event.target.checked)}",
    );
    expect(source).toContain("onClick={() => onIncludeReasoningChange(null)}");
    expect(styles).toContain(
      ".header-model-popover-context-block { grid-template-columns: 92px minmax(0, 1fr); align-items: start; }",
    );
    expect(styles).toContain(
      ".header-model-popover-context-line { display: grid; grid-template-columns: minmax(0, 1fr) auto;",
    );
  });

  it("sends the typed Host command and renders only the Host projection", () => {
    expect(source).toContain('type: "session_include_reasoning_in_context_update"');
    expect(source).toMatch(
      /includeReasoning=\{\s*activeSession\?\.runtime_profile\?\.include_reasoning_in_context \?\? false\s*\}/,
    );
    expect(source).toMatch(
      /includeReasoningOverridden=\{\s*activeSession\?\.runtime_profile\?\.include_reasoning_in_context_overridden \?\?\s*false\s*\}/,
    );
    // No optimistic state: the checkbox and the reset button read the projection.
    expect(source).toContain("disabled={!session || !includeReasoningOverridden}");
    expect(source).toContain(
      "{includeReasoningOverridden\n                      ? t(\"headerModel.includeReasoningPinned\")\n                      : t(\"headerModel.includeReasoningFollowsSystem\")}",
    );
  });

  it("labels the block and the switch in both catalogs", () => {
    expect(zhCatalog.headerModel.context).toBe("上下文");
    expect(zhCatalog.headerModel.includeReasoning).toBe("加入思考链");
    expect(zhCatalog.headerModel.includeReasoningFollowsSystem).toBe("跟随系统");
    expect(zhCatalog.headerModel.includeReasoningPinned).toBe("已单独设置");
    expect(enCatalog.headerModel.context).toBe("Context");
    expect(enCatalog.headerModel.includeReasoning).toBe("Include thinking chain");
    expect(enCatalog.headerModel.includeReasoningFollowsSystem).toBe("System default");
  });
});
