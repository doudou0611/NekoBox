# 账号托管同步验收记录

日期：2026-11-05。范围：`NekoBox` 桌面端账号同步、`NekoBox Server` 后端与管理台。本记录只陈述本次实际验证，不把本机模拟环境当作生产上线结论。

## 实现状态

- 账号注册、登录、访问/刷新令牌、退出、改密、昵称、头像、设备会话撤销。
- PostgreSQL 保存结构化资料；私有 S3/R2 兼容对象存储保存头像、封面与补充资料图片。
- 空库登录自动恢复；已有库提供「使用本地」「使用云端」「合并数据」预览与确认。
- 本地 SQLite 离线编辑通过 journal 捕获真实编辑时间，联网后按字段版本合并。
- 服务端提交幂等、单事务、提交序号、增量分页、删除墓碑、显式恢复、确认外部 ID 归并。
- 破坏性操作前创建便携资料备份和完整 SQLite 备份；云端替换后无法匹配的安装路径保留为待关联。
- 管理台提供用户数、活跃度、容量、停用/启用、撤销会话、注册设置和审计。
- 存档、邮箱验证和邮箱找回密码接口已预留但返回未启用，不提供可用上传/验证入口。

独立后端仓库位于 `../NekoBox Server`，包含服务端、管理台、共享协议 crate、部署配置和隔离验证脚本。

## 验证结果

| 检查                    | 结果                                                   | 日志                                          |
| ----------------------- | ------------------------------------------------------ | --------------------------------------------- |
| 前端 `pnpm check`       | 54 个文件 / 303 个测试通过，lint、格式、类型和构建通过 | `/tmp/nekobox-account-ui-full-final.log`      |
| 桌面 Rust 全量测试      | 730 通过，10 忽略                                      | `/tmp/nekobox-account-rust-full.log`          |
| 桌面 Rust clippy        | 通过，无警告                                           | `/tmp/nekobox-account-desktop-lint-final.log` |
| 共享协议 crate 测试     | 通过                                                   | `/tmp/nekobox-account-core-test-final.log`    |
| 共享协议 crate clippy   | 通过，无警告                                           | `/tmp/nekobox-account-core-lint-final.log`    |
| 后端服务测试            | 9 通过                                                 | `/tmp/nekobox-account-server-tests-final.log` |
| 后端服务 clippy         | 通过，无警告                                           | `/tmp/nekobox-account-server-lint-final.log`  |
| 后端 HTTP + S3 模拟集成 | 11 组检查通过                                          | `/tmp/nekobox-account-http-test.log`          |
| 管理台浏览器检查        | 通过                                                   | `/tmp/nekobox-admin-browser.log`              |
| 双桌面真实 HTTP 端到端  | 通过                                                   | `/tmp/nekobox-account-desktop-e2e.log`        |
| Linux x86_64 交叉构建   | 通过                                                   | `/tmp/nekobox-server-linux-build.log`         |
| 桌面账号 UI 浏览器渲染  | Web 预览渲染通过                                       | `/tmp/nekobox-account-ui-preview.log`         |

双桌面端到端覆盖：空库恢复、补充资料图片、另一台设备编辑同步、重复同步不误报本地编辑、云端替换后安装路径保留与重新关联、完整 SQLite 备份。

浏览器证据：

- 主仓库账号设置页：`.tools/account-sync-evidence/account-dialog.png`
- 管理台桌面端：`../NekoBox Server/artifacts/account-sync-evidence/admin-overview.png`
- 管理台移动端：`../NekoBox Server/artifacts/account-sync-evidence/admin-mobile.png`

## 未验证边界

- 未部署到真实 Linux 服务器，未配置域名、HTTPS、生产 Caddy、生产 PostgreSQL 和系统级开机自启。
- 未连接正式 Cloudflare R2；仅用本机 Moto 模拟 S3 API。
- 未验证真实公网用户规模、长周期离线设备、容量回收任务的长期运行和数据保留成本。
- 未在原生 Windows 客户端运行账号同步；桌面 Rust 测试与 Web UI 渲染通过不等于 Windows 真机验收。
- 未执行生产备份恢复演练；当前只验证了本地测试数据库和本机资源链路。
- 生产管理员创建、真实邮件、密码找回和存档同步未启用，不能按已上线能力宣传。

## 复现命令

主仓库：

```bash
pnpm check
node scripts/rust.mjs clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
node scripts/rust.mjs test --locked --manifest-path src-tauri/Cargo.toml
node scripts/rust.mjs test --locked --manifest-path crates/account-sync-core/Cargo.toml
node scripts/rust.mjs clippy --locked --manifest-path crates/account-sync-core/Cargo.toml --all-targets -- -D warnings
```

独立后端仓库：

```bash
cargo test --locked --manifest-path server/Cargo.toml
cargo clippy --locked --manifest-path server/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path crates/account-sync-core/Cargo.toml
cd admin
pnpm test
pnpm build
```

隔离 HTTP 验证需要先启动 PostgreSQL、S3 模拟器和后端，再执行：

```bash
ACCOUNT_TEST_URL=http://127.0.0.1:55440 \
ACCOUNT_TEST_DATABASE_URL=postgres://nekobox_test@127.0.0.1:55439/nekobox_account_test \
ACCOUNT_TEST_S3=1 node tests/verify-hosted-account.mjs
```
