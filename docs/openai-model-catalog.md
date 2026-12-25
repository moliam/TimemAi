# OpenAI 模型白名单

规范见 [Provider–Model 描述协议 v2](provider-model-descriptor.md)。

- `resources/provider_model_catalog.schema.json`：严格 JSON Schema，Draft 2020-12。
- `resources/openai_model_catalog.json`：v2 目录、revision 3，11 个模型。
- `resources/openai_model_catalog.sources.json`：逐页读取的原始证据、URL、抓取时间、SHA-256。GPT-6.2 Sol 另带 `guide_source`（官方推理指南快照），因为其模型页只陈述拒绝的档位、不列举支持的档位。
- `scripts/validate_openai_model_catalog.py`：离线结构、语义、证据校验与负例。

本批已把协议纳入 dimensions，记录推理初始化策略、结构化跨维度约束和协议绑定。
默认 URL 可由用户覆盖。描述仍待 runtime 接入；未改变当前接入点 UI 或请求行为。

| 模型 | 推理选项 | 初始值 | 例外 |
|---|---|---|---|
| GPT-5.6 Sol/Terra/Luna | none, low, medium, high, xhigh, max | medium | — |
| GPT-6 Sol/Luna | none, low, medium, high, xhigh, max | medium | Chat 原生函数调用固定 none |
| GPT-6 Astra | low, medium, high, xhigh, max | high | 官方未注明，取中间档 |
| GPT-6.1 Sol | low, medium, high, xhigh, max | medium | 原生函数调用禁用 Chat |
| GPT-6.2 Sol | low, medium, high, xhigh, max | high | **档位集合为推断，见下**；官方未注明，取中间档 |
| GPT-6.3 Astra | low, medium, high, xhigh, max | high | 官方未注明，取中间档；audio 输入未声明 |
| GPT-5.5 | none, low, medium, high, xhigh | medium | 无 max |
| GPT-5.5 Pro | medium, high, xhigh | high | 仅 Responses |

GPT-5.5/Pro 未注明最大输入，保留 null；Pro 未列出 streaming，记 unknown，不能推断不支持。
temperature/top_p 等未核实维度不加入配置。网页平台工具不等于 Timem Function calling。

验证：`python3 scripts/validate_openai_model_catalog.py --self-test`。

## GPT-6.2 Sol：推理档位集合是推断，不是官方事实

模型页（`developers.openai.com/api/docs/models/gpt-6.2-sol`，2026-12-18 快照）只写"The API rejects
requests that set reasoning effort to `none`"，**不列举支持的档位，也不注明默认值**。已查尽的官方来源
都没有正向清单：同代 `gpt-6.2-astra` 页措辞相同；推理指南只确认 GPT-6.2 Astra/Sol 在 Responses 与
Chat Completions 两条协议上接受该字段且拒绝 `none`；`llms.txt` 与模型总览页仅为索引。

因此上表的 `low, medium, high, xhigh, max` 是**产品决定**（2026-12-18），目的是让该模型可用；
它不是文档事实，也不能从同代模型推出——目录内已有 4 种不同的档位集合，`gpt-6.1-sol` 是唯一
"既列举又声明拒绝 none"的样本，而 6.2 Sol 是"只声明拒绝、不列举"，无先例。

约束与看护：

- 校验器把该集合钉在 `INFERRED_EFFORT_OPTIONS`，增删任一档位都会被拒（`widened_inference`）。
- 两个 profile 的 `binding_status` 必须保持 `pending_api_reference_review`，改成已审核会被拒
  （`reviewed_inference`）。运行时不消费该字段，它是这次推断唯一的机器可见痕迹。
- OpenAI 公布 6.2 Sol 的档位清单后：以官方原文替换推断集合，并把模型移出 `INFERRED_EFFORT_OPTIONS`。
- 某一档位若上游实际不接受，表现为该请求被拒（请求类终态错误，不重试、不换端点）。

## GPT-6.3 Astra：audio 输入未声明

模型页写明输入模态为 text, image, audio。目录的模态枚举（schema 与 `model_catalog.rs`）只有
text/image/video/file，运行时按白名单校验，扩枚举属于行为字段扩展、需同步消费者，本次未做。
条目只声明 `text, image`——这是页面声明的真子集，不是事实改写；audio 输入在 Timem 中尚不可用。

## 两个条目的其他来源事实

- 上下文窗口 1,050,000、最大输入 922,000、最大输出 128,000：两页 Model details 明列。
- Chat Completions 的 Function calling：两页均未像 GPT-6.1 Sol 那样写"不支持工具调用"，Endpoints 表
  为 Supported，故记 `supported`，不套用 6.1 Sol 的 `native-tools-disable-chat` 约束。
- 新页面不再提供 `Default snapshot` 行，`default_snapshot` 取页面自身的 model id。
- `required_tool_choice=true`、`binding_status=pending_api_reference_review`：未经官方 API 参考逐项审核。
