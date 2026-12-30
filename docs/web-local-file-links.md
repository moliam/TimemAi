# WebUI 本地文件链接的远程预览

## 目标

模型最终回答中的本地文件链接在远程 WebUI 里原本只能指向 `file:///...` 或本机绝对路径，远端浏览器无法打开。现在 WebUI 会识别这些链接，用户点击时向 Host 换取一个短期票据，并在新标签页打开只读预览。

## 识别范围

- `file:///absolute/path`（含 URL 编码、Windows 盘符路径）
- 当前 Session CWD 下的绝对路径
- `./`、`../` 开头或带扩展名/目录分隔符的相对路径；也支持 `Dockerfile`、`Makefile` 等常见无扩展名文件以及 `run#L2` 形式的脚本链接
- 支持单行定位 `src/main.rs#L150`、`src/main.rs:150` 和 `src/main.rs:150:8`（只定位到行）。先拆分位置再解码路径，文件名本身的冒号可写作 `%3A`。不透传原查询串和任意片段。

普通站内路由（如 `/docs`、`/settings/...`）、`http(s)`、`mailto`、锚点和协议相对 URL 不会被误判为本地文件。

## 交互

1. Markdown 链接渲染为本地文件链接，点击不会直接导航到本机路径。
2. 前端先打开空白新标签页并显示“正在创建临时预览”。
3. 前端调用 `POST /api/file-preview-links`，携带 Session ID 与归一化路径。
4. Host 校验路径后生成 128-bit 随机票据，返回 `/api/file-preview/<ticket>`。
5. 新标签页带上 WebUI 的语言和明暗主题。若原链接指定了行号，预览地址还包含 `line=150#L150`：Host 根据查询参数选择那一页，浏览器根据片段滚到目标行并高亮。超出预览范围时明确提示。

## 阅读体验

- 页头显示文件名（悬停可见根目录下的相对路径）、语言或类型、大小和下载入口。图片可点开原图。
- **Markdown（`.md` / `.markdown`）默认渲染为排版文档**：标题、列表、任务列表、表格、引用、代码块高亮、脚注和删除线；页头提供“查看源码”，带 `#L<n>` 的链接仍直接打开带行号的源码视图。原始 HTML 不执行，`javascript:`/`data:`/`file:` 链接和相对链接降级为文本，远程图片由 CSP 拦截。渲染结果不缓存，票据到期即释放。
- **HTML（`.html` / `.htm`）默认以 Timem 样式阅读**：支持标题、段落、列表、表格、引用、代码和基本文字格式。保留链接的文字，不保留导航目标。可用“查看源码”切换，带 `#L<n>` 的链接直接打开源码；两种视图都能下载原文件。只支持 UTF-8，超限或不可读时显示源码或既有错误提示。
- HTML 可显示同目录或其子目录中的 `.png`、`.jpg`、`.jpeg`、`.svg`（例如 `images/chart.png`），以及内联 `<svg>`。SVG 由 resvg 在 Host 端转成 PNG，支持常见形状、路径、变换、填色、描边和渐变；不加载字体或其他资源，不保证 SVG 文字或特效的保真。图片不可用时保留 `alt`（内联 SVG 使用 `aria-label` 或“SVG”）。
- HTML 中仅将纯文本 `<pre class="mermaid">…</pre>` 或单个 `<pre><code class="language-mermaid">…</code></pre>` 视为 Mermaid；普通代码不猜测。使用 Timem 自带的同一 Mermaid 引擎，显示生成的图片（文字由浏览器字体显示），失败则保留图的文字源码。无需网页脚本、CDN 或外部字体。
- **CSV/TSV 默认渲染为表格**：首行作表头，单元格全部转义，不计算公式；超过行/列/输出预算时提示并保留“查看源码”。
- 所有源码文本均显示可点击的行号。长行默认折行，可关闭换行横向滚动，行号栏固定。复制多行时保留空行、不带行号。每页 1,200 行，两端各多展示最多 10 行上下文。导航栏可翻页或返回链接指定行。
- Host 使用 syntect 与 two-face 扩展语法库，按文件名、扩展名和已读取的首行（如 shebang）识别语言。支持 C/C++、Rust、Python、Go、Java、Kotlin、Swift、JavaScript、TypeScript/TSX、Shell、SQL 和多种配置格式等。未知类型仍可按行阅读。[语法库来源及许可证](https://github.com/CosmicHorrorDev/two-face/blob/v0.4.3/generated/acknowledgements_full.md)。

## 安全边界

- 聊天里的文件链接每次点击都申请新票据。票据只存在 Host 内存中，自签发起 10 分钟内可重复使用，访问不续期；最多 128 张，超限先淘汰最旧的，Host 重启后全部失效。
- 远程签发需通过 WebUI 认证。预览 URL 不携带长期 access token，但能连接到 Host 且持有该 URL 的人可在有效期内访问该文件，勿转发。过期会阻止新的请求（包括翻页、刷新、下载），不会清除已加载或保存的内容。
- 只允许当前 Session CWD 和配置的 workspace 根目录内的常规文件；目标路径在签发与访问时都会 `canonicalize`，拒绝 `..`、绝对路径越界和符号链接逃逸。
- HTML 阅读视图不保留原网页的样式、脚本、表单、框架、音视频、跳转、外部资源或任意内嵌内容；使用明确的静态标签/属性白名单。作者提供的 `data:`、`srcset`、远程或绝对 URL、查询或片段、百分号编码路径、上级路径、符号链接及 Windows 目录联接均不作为图片资源使用。允许的图片必须位于 HTML 文件的规范化父目录与既有授权根目录内，Host 验证并嵌入，浏览器不再请求这些文件。独立打开 SVG/XML 仍看源码。
- Markdown 由 comrak 解析，原始 HTML 不透传；输出再经 ammonia 统一限制标签、属性、协议和相对链接。类型识别只决定尝试哪种易读视图，任何内容检查或解析失败都退回源码。
- 预览页使用严格 CSP、`no-store`、`no-referrer`、`nosniff`，不执行脚本；语法高亮在服务端生成转义 HTML，不加载外部脚本、样式或语法资源。
- 文本预览最多 1 MiB，图片最多 16 MiB，下载最多 64 MiB；超限时只显示截断提示或拒绝下载。
- 文本渲染最多并发 4 个任务，忙时返回 503。单行超过 4 KiB 或单页超出 256 KiB / 40,000 个样式片段的高亮预算时，相关行降级为带行号的纯文本并提示。Markdown 输出超过 2 MiB 时退回源码；CSV 最多 2,000 行、100 列，输出超过 2 MiB 时退回源码。
- HTML 输入最多 1 MiB、24,000 个节点、96 层，输出最多 2 MiB；每页最多尝试 16 个相对图片引用，共读取 1 MiB。每个 PNG/JPEG 最多 512 KiB、4 百万像素且边长不超过 4,096。每个 SVG 最多 128 KiB，每页最多尝试 6 张；输出边长不超过 2,048、每张 1 百万像素、总计 2 百万像素。最多尝试 2 个 Mermaid，生成图数据合计最多 1 MiB；更多限制见[预览组件](file-preview-architecture.md)。
- 下载以 `application/octet-stream` + attachment 返回，文件名做 ASCII 安全化。

## 测试看护

先区分[浏览器的链接识别](../interfaces/web/src/file_links.tsx)与 [Host 的签发和只读预览](../applications/timem/src/server/file_preview/mod.rs)。从仓库根目录运行 `pnpm --dir interfaces/web exec vitest run tests/file_links.test.ts tests/markdown_render.test.tsx` 检查前者。后者的产品用例需要真实二进制：[stream-preview-product.mjs](../interfaces/web/tests/browser/stream-preview-product.mjs) 的阅读器场景要求 `STREAM_PREVIEW_PROTOCOL=native`、默认 `normal` 场景且开启流式界面；可用 `TIMEM_STREAM_TEST_BINARY` 指向已构建的绝对路径。

```bash
STREAM_PREVIEW_PROTOCOL=native STREAM_UI_MODE=true node interfaces/web/tests/browser/stream-preview-product.mjs
```

- Rust `file_preview` 单测：canonical root 边界、票据 TTL 和容量、图片类型、下载文件名。
- Host `web_host_tests`：签发、越界拒绝、未认证访问、跨语言实际着色、跨行注释、转义、超长行、分页、目标越界、二进制和图片入口；Markdown 的标题/表格/任务列表/代码高亮、原始 HTML 转义、危险链接降级、`#L` 强制源码、CSV/TSV 表格转义与回退。
- Bridge 路由测试：`POST /api/file-preview-links` 与 `GET /api/file-preview/:ticket` 的方法约束。
- Web `file_links.test.ts` 和 Markdown 渲染测试：文件路径、行列后缀、片段与链接文字；`stream-preview-product.mjs` 用真实 Host 和 Chrome 验证聊天链接直达 TypeScript 第 1350 行、明暗主题、宽窄屏、横滚、行号点击及复制空行；同时验证 Markdown 默认渲染、表格/任务列表/代码高亮、无脚本执行和“查看源码”切换。HTML 场景验证从聊天点击签发的票据、静态结构、PNG/JPEG、两种 SVG、中文 Mermaid、回退、语言/明暗、行链接和下载，并观测阅读页不发起网络子请求。

## 当前限制

模型若链接到 Session CWD/配置 workspace 之外的文件（例如 `/tmp/...`），预览会明确失败而不是放宽边界。这样远程 WebUI 不会因为一条 Markdown 链接获得任意本机文件读取能力。
