# NekoBox 账号登录窗口对接验证（2026-11-05）

## 本次实现

- 默认打开 NekoBox 账号页，顶部切换为“NekoBox 账号 / 第三方登录”。Bangumi、Hikarinagi、HIKARI FIELD、NextMoe 位于第三方页；定向来源入口仍选中对应来源，并记住窗口内最后选择。
- 复用现有原生账号和同步服务，提供手动服务器地址、连接测试、登录、注册、确认密码、设备名称、退出、同步重试、自动同步、容量、昵称、头像、密码和登录设备管理。
- 首次同步保留本地 / 云端 / 合并选择及确认备份，展示服务端预览的新增、更新、删除、不变数量和过期时间。
- 使用主题颜色、共用账户品牌卡片、滑动选项指示和卡片高度过渡；验证明暗主题、390px 窗口与减少动态效果。
- 修正密码输入与自动填充语义。确认密码退场时禁用输入并取消必填，避免快速切回登录后被隐藏字段阻止提交。退出后返回登录模式并清理敏感表单。
- 连接测试和认证前公开请求 `/api/v1/capabilities`，检查 `protocol_version`、`min_client_protocol_version`，不兼容时不发送登录凭据。服务器根地址自动补齐 `/api/v1`；沿用 HTTPS 及本机回环 HTTP 测试策略。

## 依据

本次在本机读取独立服务端仓库的 `docs/data-model.md`、`docs/client-integration.md` 及认证、预览响应源码，并复用客户端既有 `src-tauri/src/backend/nekobox_account/` 和 `crates/account-sync-core/`。

没有重写统一数据层、部署服务器或迁移用户资料库。本工作区原有的协议 crate 与版本修改不属于本次提交范围。

## 验证

- 前端类型检查、修改文件 ESLint 与 Prettier、生产构建通过。
- 前端 Vitest：55 个文件 / 303 个测试通过；发布清单测试：7 个通过。首次与原生依赖编译并行时路由导入测试触发默认 5 秒超时；限制两个 worker 并将测试上限设为 15 秒后全量通过，未修改业务测试断言。
- `node scripts/verify-nekobox-account.mjs`：隔离桌面 IPC 流程通过，覆盖连接配置、注册密码不一致、登录与退出、密码掩码、首次预览与确认、同步失败重试、图片未完成状态、自动同步、登录设备、四个第三方入口、记住选择、明暗主题、窄屏和减少动态效果。
- `node scripts/verify-accounts.mjs`：35 项第三方授权与同步回归通过。
- `node scripts/verify-account-cards.mjs`：48 组布局、授权过期、隔离登录、密码清空、快速切换及动态效果通过。
- 原生账号模块测试：6 个通过、1 个 PostgreSQL / S3 集成测试跳过；全部 target 的 Clippy 通过且无警告。新增本机 HTTP 测试验证协议不兼容时仅发送公开能力请求，不发送认证头或密码。

主要日志在 `/tmp/nekobox-login-{ui,rust,clippy,frontend-tests,release-tests,build}.log`，第三方回归日志在 `/tmp/nekobox-accounts-ui.log` 和 `/tmp/nekobox-account-cards.log`。

截图：`.tools/nekobox-login-evidence/`（登录页明暗主题与窄屏、已登录账号页）；均为隔离测试数据。

## 未验收

- 未提供真实测试服务器地址；本机 `127.0.0.1:55440` 未运行账号服务。本次浏览器账号操作为隔离 IPC，原生新增网络测试为临时本机 HTTP 服务，不代表真实服务器注册或跨设备同步验收。
- 原有需要 PostgreSQL / S3 的双桌面真实 HTTP 测试仍需另行启动环境。
- 未执行原生 Windows 登录、系统凭据库和公网对象存储验收，未创建发布包。
