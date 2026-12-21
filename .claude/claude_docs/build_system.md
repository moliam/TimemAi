# Rust 工作区与 Web 内嵌构建
<!-- Topic: build_system | Created: 2026-12-21 | Updated: 2026-12-21 -->
<!-- Size: ~54 lines | Archive at: 600 lines -->

## §Quick Reference
- 从仓库根运行。Rust 2021 edition，构建 `timem` 需 rustc 与 Cargo 均 ≥ 1.89.0；Web 参照 CI 的 Node 24 和 `interfaces/web/package.json` 的 pnpm 11.7.0。
- Rust 依赖 `cargo fetch --locked`；Web 依赖 `pnpm --dir interfaces/web install --frozen-lockfile`。
- 快速编译检查 `cargo check --workspace --all-targets --locked`。
- 更新内嵌界面先 `pnpm --dir interfaces/web build`，再 `cargo build --locked -p timem --bin timem`。
- 优化构建 `cargo build --locked --release --bin timem`，默认产物 `target/release/timem`（Windows 加 `.exe`）。
- 交付门禁 `scripts/ci.sh`；流程与范围见 `docs/development.md`。

Related files: [project_structure.md §目录与包] [testing.md §专项门禁] [hardware_ops.md §安装选择]

## §工具链
- 根 `Cargo.toml` 定义 workspace 成员、版本与 edition。实际跨 crate 依赖查各包 manifest；`Cargo.lock` 锁定 Rust 解析结果。
- 产品最低版本看 `applications/timem/Cargo.toml` 的 `rust-version` 与 `install-msrv` CI；安装脚本自动选择兼容工具链，不等于终端直接运行 `cargo` 会自动切换。
- 前端锁文件 `interfaces/web/pnpm-lock.yaml`，构建脚本是 `tsc --noEmit && vite build`。不要在仓库根用 npm 生成另一套锁。
- 本地先核对 `rustc -V`、`cargo -V`、`node -v`、`pnpm -v`；CI 环境以 `.github/workflows/ci.yml` 为准，不把 CI 的编译参数当默认本地 profile。
- 全量检查另需 Python 3、Shell 工具、expect、可用 Chrome 和平台能力；Linux 的委派要求见 [testing.md §专项门禁]。
- 仅消费已提交的 `interfaces/web/dist` 时，无需 Node 也能编译统一二进制；开发 Web 与刷新发布资产才需前端工具链。

Related: [hardware_ops.md §安装选择] [testing.md §专项门禁]

## §构建顺序
改动 Web 源码后，按下列顺序验证真实 Host（不是单独的开发服务器）：

```bash
pnpm --dir interfaces/web install --frozen-lockfile
pnpm --dir interfaces/web test
pnpm --dir interfaces/web build
cargo build --locked -p timem --bin timem
target/debug/timem --version
```

- `applications/timem/build.rs` 扫描 `dist`、生成静态资源匹配与压缩副本，并查找唯一 `assets/mermaid.worker-*.js` 供图示程序使用。
- Cargo 构建不会代跑 Vite。只改 `src` 再重启旧程序不会更新内嵌页面；重编后也要确认实际启动的是新文件。
- `pnpm --dir interfaces/web dev` 只启动前端开发服务，不能证明 Host 命令、快照或重连正确。隔离启动见 [hardware_ops.md §启动与访问]。
- Rust-only 改动按包检查，例如 `cargo check -p agent_core --locked`。测试选择见 [testing.md §Rust 定位]。

Related: [hardware_ops.md §启动与访问] [testing.md §Web 验收] [troubleshooting.md §构建与验收]

## §交付物
- `interfaces/web/dist` 受版本控制。Web 源码变化需重建并随源码提交，解释入口 HTML、引用哈希、旧块移除及新增块；不可手改打包文件。
- 开发中用 `git status --short --untracked-files=all -- interfaces/web/dist` 查新增块，`git diff --stat -- interfaces/web/dist` 看已跟踪差异。
- `git diff --exit-code -- interfaces/web/dist` 用于干净基线或索引已含预期产物后的再构建比对。仅此命令不报告未跟踪文件，不能代替检查状态。
- `.github/workflows/release-assets.yml` 的目标矩阵是 Windows x64 MSVC、macOS x64/arm64 和 Linux x64/arm64。Linux 发行构建与本地普通 release 构建的 libc 基线不同。
- 版本核对 `scripts/version_consistency_check.sh`；打包自测 `scripts/package_release_assets.sh --self-test`。发布规约查 `docs/release-management.md`、`docs/manual-release-smoke.md`。
- 编译、安装、发版是三项不同授权。未明确要求不改用户安装、不打 tag、不推送或发布。

Related: [project_structure.md §目录与包] [hardware_ops.md §安装选择] [hardware_ops.md §升级与诊断]

---
*Updated: 2026-12-21 | Reason: Created by /init1；同步产品最低工具链要求*
