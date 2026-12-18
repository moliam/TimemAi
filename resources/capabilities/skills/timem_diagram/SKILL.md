---
name: timem_diagram
description: 简单图直接写 Mermaid。需试画、检查或调试 Mermaid / SVG 时用本 Skill 的命令行；支持按 ID 引用、读回图源。
---

简单图直接写闭合的 `mermaid` Markdown 块即可，不用调用命令。

**试画与检查**

需要试画、检查或调试时，用 `run_bash` 前台执行（`timeout_ms: 15000`）。`TIMEM_CLI` 由当前会话提供。

1. `draw`：从标准输入传入无围栏的完整图源。用带单引号的结束符，避免 shell 展开。画受限 SVG 时把 `mermaid` 换成 `svg`。

```bash
"$TIMEM_CLI" diagram draw mermaid <<'DIAGRAM'
flowchart LR
  A[输入] --> B[结果]
DIAGRAM
```

2. 成功时从 stdout 的 JSON 取草稿 `id` 并查看 `check`。失败时看 stderr，修正后再试。确认画好后只发布选定的图，把下例中的 `<id>` 换成完整 ID：

```bash
"$TIMEM_CLI" diagram publish <id>
```

Windows 用 `run_powershell`，输入使用 UTF-8 和单引号 here-string：

```powershell
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)
@'
flowchart LR
  A[输入] --> B[结果]
'@ | & $env:TIMEM_CLI diagram draw mermaid
exit $LASTEXITCODE
```

发布用 `& $env:TIMEM_CLI diagram publish <id>; exit $LASTEXITCODE`。

**引用和读回**

- **只提及**：直接写 ID 或用行内代码包住 ID。说明引用语法时，把整个示例包在四个反引号的代码块里。
- **原位显示**：在正文或最终回答中，把 `publish` 返回的 `reference` 原样独立成块，前后留空行。开头为三个反引号加 `timem-artifact`，中间一行只写完整的已发布 ID，最后一行用三个反引号闭合。不要为引用重复发布，不要编造 ID 或引用草稿。
- 用户提供 ID 或需要查看原图时，用 `readfile` 读取 `timem://artifacts/<id>`（将 `<id>` 换为完整 ID）。可分段读本会话的图源。`runtime_metadata.artifact.status` 为 `draft` 或 `published`，后者可直接引用 `artifact.reference`。发布超时或回执不明时先这样查状态，已发布就直接引用，不要盲目重发。

**格式约束**

Mermaid ≤12000 个 UTF-16 单元，不加配置。受限 SVG ≤16 KiB，默认 xmlns="http://www.w3.org/2000/svg"。viewBox 从 0 0 开始，每边 64–2048，≤200 万像素，≤160 个元素。仅 g、基础形状、path、text；颜色用十六进制或 none。禁样式、变换和引用。
