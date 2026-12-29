# 本地文件预览组件

## 目标与边界

`applications/timem/src/server/file_preview/` 是一个只读预览组件：票据授权、路径规范化、大小与并发预算保持不变，类型识别只决定“尝试哪种易读视图”。任何内容检查或解析失败都退回源码，识别错误不会扩大文件访问权限。

## 模块划分

```text
file_preview/
  mod.rs        票据、路由、查询参数、分派
  detect.rs     保守类型识别（扩展名 + 图片类型）
  reader.rs     页面框架、源码行视图、统一错误页
  code.rs       共享 syntect/two-face 高亮
  markdown.rs   comrak 解析 + ammonia 清洗
  html.rs       HTML5 树选择 + ammonia 清洗 + HTML 预算
  html_images.rs HTML 后代资源的有界读取与类型校验
  html_art.rs   离线 SVG 栅格化，复用既有 Mermaid worker
  csv.rs        CSV/TSV 表格
  preview.css   按 family 作用域的样式
```

依赖方向：`mod -> detect/reader/renderers`；渲染器不接触票据、授权、路由；`detect` 不依赖渲染库。新增类型时扩展 `detect`、新增一个渲染器和一个 match 分支，并补测试与样式。

## 类型矩阵

| 类型 | 默认视图 | 渲染 | 操作 | 预算 |
|---|---|---|---|---|
| Markdown `.md` `.markdown` | 排版文档 | comrak + ammonia；原始 HTML 转义，危险协议/相对链接降级，代码块高亮 | 查看源码、下载、`#L` 直达源码 | 输入 1 MiB，输出 2 MiB |
| HTML `.html` `.htm` | 静态排版 | scraper + ammonia；图片按限定能力嵌入，无原站样式或导航 | 查看源码、下载、`#L` 直达源码 | 输入 1 MiB、24,000 节点、96 层、输出 2 MiB |
| 源码/纯文本/未知 | 源码 | 行号、语法高亮、分页、换行 | `#L`、下载、换行 | 1,200 行/页，高亮预算 |
| CSV/TSV | 表格 | `csv` crate，首行表头，单元格转义，不计算公式 | 查看源码、下载 | 2,000 行、100 列、2 MiB |
| 位图 | 图片 | `<img>` 适配，点开原图 | 下载、原图 | 16 MiB |
| 二进制 | 提示 | 不展示内容 | 下载 | — |

## 安全与生命周期

- 原始 HTML 不透传；ammonia 统一限制标签、属性、协议与相对链接；CSP `default-src 'none'`，无脚本、无外部资源。
- 渲染器无 HTTP 网络、无写文件、无子进程；票据不会直接返回其他资源。唯一相对引用例外是 HTML 正文的普通 `img[src]`：同一规范化父目录下的本地 PNG/JPEG/SVG，位于票据根目录内，从根开始以句柄逐级检查、不追随链接/重解析点；Windows 非磁盘前缀不读取后代图。无资源路由、缓存或额外票据状态。
- HTML 先选择静态结构及合格的图，再由 ammonia 做最终标签/属性校验。作者的图片 URL 全部清除，仅用内部槽位注入已验证或生成的图数据；HTML 阅读页 CSP 的 `img-src data:` 不适用于源码、Markdown 或其他预览页。作者 SVG 不作为 DOM 或原始 SVG 图片直接下发；Mermaid 的 SVG 图片只来自受限引擎，不作为 DOM 内容。
- SVG 使用锁定的 `roxmltree`（禁用 DTD，2,048 节点、48 层）和 `resvg/usvg`（关闭字体、系统字体及嵌套位图解码功能；拒绝本地/远程/嵌入图资源）。支持常见形状和局部绘图样式，不支持滤镜、动画、mask/pattern/use、嵌入文档、外部/嵌套图像或 SVG 文字。单张输出 PNG 最大 512 KiB。
- Mermaid 只接受明确标注的纯文本块；从同一个 `renderDiagram` 获取生成图片，QuickJS 允许最多 12,000 UTF-16 单元、48 MiB 堆、512 KiB 栈、每次 5 秒。引擎和浏览器 Worker 使用相同的安全、结构、工作量和输出配置。只消耗既有 4 个文本渲染槽，不写草稿或走发布路径。图片/像素/合计输出上限见[阅读体验](web-local-file-links.md)。
- 点击时才渲染，渲染结果不缓存；票据最多 128 张、10 分钟失效，Host 重启清空。聊天里的原链接长期有效，下次点击重新签发。
