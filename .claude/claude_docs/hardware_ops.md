# 安装、运行与平台资源治理
<!-- Topic: hardware_ops | Created: 2026-12-21 | Updated: 2026-12-21 -->
<!-- Size: ~61 lines | Archive at: 600 lines -->

## §Quick Reference
- 本项目没有专用烧录流程。按 OS 选预编译包或源码安装；正式说明 `docs/install-and-configuration.md`。
- `timem` 默认本机 Web；`timem --no-open` 不自动开浏览器；`timem --shell` 是独立终端；`timem attach` 附接既有 Web Host。
- 隔离启动：`timem --no-open --space "$TEST_MEM"`，先保证变量为专用、非空绝对目录，且没有其他 Host 占用。
- `timem --help`、`timem --shell --help` 区分入口；`timem --version` 确认运行的二进制。
- `--public` 改变网络暴露面，不是本地调试的必要参数。不要分享带令牌的地址。
- 资源上限看 `docs/instance-resource-caps.md`，进程监管看 `docs/run-bash-job-supervision.md`。

Related files: [build_system.md §交付物] [data_model.md §空间与配置] [api_overview.md §访问边界]

## §安装选择
- 发行归档：按平台和架构取对应二进制及 `.sha256`，核验后使用；不需要 Node 或单独的 Web 服务。
- 已有源码，Linux/macOS 入口 `./install.sh`；Linux 需 C 编译器、make、curl、pkg-config、CA 证书，macOS 需 Xcode Command Line Tools 和 curl。
- Windows 源码安装入口 `install.ps1`，使用 x64 MSVC Rust 与 Visual C++ Build Tools；支持范围核对 `docs/windows-support-matrix.md`。
- 安装器先检查当前 rustc 与 Cargo，再查找本机兼容工具链，必要时通过 rustup 补装最低版本，不切换已有默认值。仅预取本机目标依赖，预取与编译使用同一套工具链。
- `TIMEM_SHELL_SKIP_RUST_INSTALL=1` 只允许使用已安装的工具链；未找到兼容版本会在下载依赖前停止。
- 安装脚本会改变本机，日常开发验证用 [build_system.md §构建顺序] 的本地可执行文件，不以安装或升级替代测试。
- `timem-web` 是兼容链接或转发脚本，不是第二个程序。默认提醒资源为 `resources/reminder_tips.json`；资源根覆盖看 `TIMEM_RESOURCES_DIR`。

Related: [build_system.md §工具链] [build_system.md §交付物] [project_structure.md §启动路径]

## §启动与访问
- 默认仅回环监听。未指定端口时默认 MEM 优先 13764；自选 MEM 按路径取稳定首选端口。端口被占时可在 12345–23456 自动选择，以实际启动结果为准。
- `--port` 显式选择优先。不同 MEM 允许并发；同一 MEM 已被占用时不要删锁。需要连接现有会话优先 `attach`，详见 [project_structure.md §启动路径]。
- 只有明确需要远程访问才启用 `--public`，此时监听所有接口，远端浏览器、API、上传及 WS 均需有效访问凭据。`--public-host` 作用于通告地址。
- 回环例外仍有请求来源与 Host 校验，见 [api_overview.md §访问边界]。诊断信息中去除令牌、真实主机名和工作目录。

Related: [api_overview.md §访问边界] [project_structure.md §启动路径] [data_model.md §空间与配置]

## §配置来源
- 启动 Web 无需模型密钥；在目标会话配置模型服务。环境变量可为新会话提供默认值，不能靠修改一个会话推断其他会话已更新。
- `env_template` 是参考，程序不自动加载 env 文件。只显式加载自己核验过的本地配置，工作区不保存真实值。
- Shell 启动/恢复优先级：命令行 > 非空进程环境 > 会话缓存 > 缺省。空环境值不会清掉已有非空缓存。
- `--space` / `TIMEM_SPACE` 选 MEM；`--data-dir` / `TIMEM_DATA_DIR` 已不支持。配置文件归属见 [data_model.md §空间与配置]。
- 接入点默认只跟随同源重定向，显式允许跨源也不转发原有认证与自定义 Header。私有 CA 针对单个接入点，不替换系统信任根。

Related: [data_model.md §空间与配置] [prompt_skills.md §模型与工具]

## §作业治理
- `core/agent/src/resource_caps.rs` 的 CPU、内存比例以整机总量为基准，缺省各 85%，针对实例管理的作业树，不是每个会话各分一份。
- `TIMEM_SYSTEM_CPU_CAP_PERCENT`、`TIMEM_SYSTEM_MEM_CAP_PERCENT` 提供初值，已有明确设置优先；配置值不是内核已生效的证据。
- Linux 依赖可写且已委派的 cgroup v2 子树。Runtime / Session 层是聚合观察域，实际进程归 Job 叶子；`cpu.max` 节流与 `memory.max` 硬限不同。
- 进程组降级不能保证追踪脱离组的后代。不要仅凭 PID、父子关系或旧日志推断所有权；也不能把资源上限与取消后代、回收退出码混为一谈。
- 区分平台不支持和当前权限不可用。核对 `core/platform/src` 的实现及状态返回，不把某个平台的设施写成跨平台保证。

Related: [architecture.md §职责边界] [troubleshooting.md §实例与作业] [testing.md §专项门禁]

## §升级与诊断
- 二进制升级入口 `upgrade.sh` / `upgrade-online.ps1`，卸载入口 `uninstall.sh` / `uninstall.ps1`；先核实来源、目标、备份和用户授权。
- 替换磁盘文件不等于运行中进程已切版。Unix 重新启动后使用新版本；Windows 更新前先按文档退出以免文件占用。
- 启动异常先区分模式、安装路径与 MEM 独占，再看 `<MEM>/diagnostics/timem-web/` 内有界的启停记录，不把真实诊断文件入库。
- 生命周期记录不是模型请求审计。回退旧二进制前阅读 [data_model.md §恢复与保留] 的单向兼容边界。

Related: [data_model.md §恢复与保留] [troubleshooting.md §实例与作业] [build_system.md §交付物]

---
*Updated: 2026-12-21 | Reason: Created by /init1；同步安装器工具链选择规则*
