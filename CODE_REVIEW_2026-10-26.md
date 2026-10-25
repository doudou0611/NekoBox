# NekoBox 全量代码 Review 报告

- 日期：2026-10-26
- 范围：当前工作区全部源码（src/ 前端、src-tauri/ 后端、scripts/、配置与未提交改动），只检查、不修改。
- 方式：自动化门禁全量执行 + 关键模块人工走读（启动链路、更新器、自定义协议、启动器与进程监控、扫描导入、云存档/WebDAV、数据库迁移、备份打包、凭据与网络、前端 store/事件/计时器）。

## 一、门禁执行结果（本机实测）

| 检查项            | 结果 | 说明                                                            |
| ----------------- | ---- | --------------------------------------------------------------- |
| pnpm typecheck    | 通过 | vue-tsc 无错误                                                  |
| pnpm lint         | 通过 | ESLint 0 警告（--max-warnings 0）                               |
| pnpm test         | 通过 | Vitest 53 文件 298 用例全过；release-update.test.mjs 6 用例全过 |
| pnpm rust:check   | 通过 | 2 个 dead-code 警告（见问题 6）                                 |
| pnpm rust:test    | 通过 | 526 通过 / 8 忽略                                               |
| pnpm rust:fmt     | 通过 | 无格式问题                                                      |
| pnpm rust:lint    | 失败 | clippy -D warnings 下 10 个错误（见问题 2）                     |
| pnpm format:check | 失败 | Prettier 15 个文件不合规范（见问题 3）                          |
| pnpm build        | 通过 | Vite 构建成功                                                   |

结论：类型、单测、构建全部干净；仓库自带的 pnpm check 聚合门禁当前必然失败（clippy + prettier）。

## 二、发现的问题

### P1（应优先处理）

#### 1. 版本号未随 0.4.7 提交同步，更新链路会失效

- 提交 e75b9ac2（"0.4.7"）没有改动 package.json、src-tauri/Cargo.toml、src-tauri/tauri.conf.json，三者仍为 0.4.6。
- 影响：src-tauri/src/updates.rs 用 env!("CARGO_PKG_VERSION") 与 Release 版本比较，0.4.6 的可执行文件会认为 0.4.7 有更新；反过来发布 latest.json 时 scripts/release-update.mjs 校验的是当前源码版本，二者对不上，实际打出的 0.4.7 包永远无法通过自身更新器升级到后续版本。
- 建议：把三处版本一次性提到 0.4.7（并同步 src-tauri/Cargo.lock 内本包版本），或在发版脚本中加"三处版本一致"的硬校验。

#### 2. Clippy 严格门禁失败（10 个错误）

pnpm rust:lint（clippy --all-targets -- -D warnings）当前不可用：

- src-tauri/src/backend/fonts.rs:140 — manual_is_multiple_of（out.len() % 4 != 0）。
- src-tauri/src/backend/import_metadata.rs:423 — &field.provider == provider 需要多余取引用。
- src-tauri/src/backend/saves/mod.rs:100、:118 — 创建了立即被解引用的引用。
- src-tauri/src/backend/app_settings.rs:291、:296、:300 与 src-tauri/src/backend/metadata_sources/tests.rs:1117 — field_reassign_with_default。
- src-tauri/src/backend/showroom_art.rs:920、:943 — explicit_auto_deref。
- 另有 src-tauri/src/database/application_backup.rs:400（refresh_game_ids）、:516（commit_metadata_refresh）两个 dead-code 错误，见问题 6。

这些多为风格/写法问题，不改变行为，但会挡住 CI 与本地 pnpm check。

#### 3. Prettier 检查失败（15 个文件）

pnpm format:check 列出：.vitest/json/output.json、MIXED_SCRAPING.md、src/components/account/account.css、src/components/activity/activity.css、src/components/activity/ActivityCorrection.vue、src/components/GameStatusSelect.vue、src/components/OwnedMetadataDialog.vue、src/components/settings/GalleryColumns.vue、src/components/settings/TitleLanguageSettings.vue、src/components/WindowCloseDialog.vue、src/detail-workspace.css、src/services/detailWorkspace.test.ts、src/services/detailWorkspace.ts、src/sidebar-tools.css、src/ui-foundation.css。

一条 pnpm format 即可收敛；但 .vitest/json/output.json 属于构建产物，建议改为忽略或移出 git 跟踪（见问题 9）。

#### 4. 新增的 watchStartupTypography 存在 watcher 泄漏与脆弱依赖

位置：src/composables/useTypography.ts 与 src/services/startupTypography.ts（均为未提交改动）。

- 泄漏：watchStartupTypography() 在 prepareStartupTypography()（src/main.ts 的普通 async 函数）里被调用，不在组件 setup 内，watch 的 effect 永远不会被 stop，App 生命周期内常驻。
- 脆弱：启动路径里 settings 到达时机不同，回调解构 ([loaded]) 只消费第一个依赖（fontLibrary.loaded），settings 的应用依赖 typography 引用变化顺带触发。当前碰巧工作，但未来一旦调整依赖数组或解构，字体就应用不上。
- 叠加：App 挂载后 useTypography() 又注册了自己的 watchEffect(applyTypography)，启动期两套 watcher 同时写 --font-body / --font-display。
- 建议：watchStartupTypography 返回 stop handle 并在 prepareStartupTypography 的 finally 中调用；或直接在 loadAppSettings 与 ensureFont 完成后显式调用 applyTypography，去掉常驻 watcher。

### P2（建议处理）

#### 5. 启动验证脚本硬编码 macOS 字体路径

scripts/verify-startup-loading.mjs（未提交改动）读取 /System/Library/Fonts/Supplemental/Georgia.ttf 作为 FontFace 固定数据。Windows 上该文件不存在，脚本会直接崩溃，无法在 Windows 复跑同一门禁。建议改为随仓库提交的小字体文件或脚本目录内生成。

#### 6. 备份数据库模块存在从未调用的方法

src-tauri/src/database/application_backup.rs:400 refresh_game_ids、:516 commit_metadata_refresh 均无调用方。要么删除，要么 #[allow(dead_code)] 并注明保留原因。

#### 7. updates.rs 的 open() 在 macOS 分支持锁等待浏览器进程

src-tauri/src/updates.rs 的 fn open：开头 let pending = state(app)?; 取得 MutexGuard，macOS 分支用 /usr/bin/open 的 status() 同步等待浏览器返回时锁仍在作用域内。影响：打开浏览器期间 get_app_update_status 等命令全部阻塞，前端要等浏览器退出才能拿到状态。建议计算完 url 后立即 drop(pending)，并用 spawn 不等待进程。

#### 8. 多处持锁调用重活，缺统一锁层级

以下模式当前未观察到死锁（rust:test 全过），但缺少锁层级约定，后续改动容易踩中：

- src-tauri/src/backend/launch.rs 启动监控线程在持 launch_lock 时调用 automatic_save_backup（内部获取 saves/backups）；而 updates.rs 的 install 获取顺序是 operation_gate(写) -> launch_lock -> saves -> transfers -> backups -> metadata_refresh，两处顺序不一致。
- src-tauri/src/commands/local.rs 的 begin_hikarinagi_login：在 operation_gate.read() 下调用登录流程，窗口 Destroyed 回调又可能并发触发 cancel，依赖 LoginFlow 幂等保护。
- 建议：在后端模块文档写死锁层级（operation_gate 最外层，launch_lock -> saves -> backups 等），并让 install 与启动线程遵循同一顺序。

#### 9. .vitest/json/output.json 被 git 跟踪

该文件是 Vitest 报告产物，每次跑测试都会弄脏工作区（本次 review 期间即变为 modified）。建议加入 .gitignore 并 git rm --cached。

### P3（低风险 / 风格）

#### 10. updates.rs 的 open() 依赖 allow(unreachable_code)

Windows 分支用块表达式提前 return，末尾 Ok(true) 靠 allow 压警告。可把各平台实现拆成 cfg 函数，主干只保留一处调用。

#### 11. metadata_parallel 测试注释过期

注释写 "bangumi/steam only"，实际 fixture 启用 metadata_sources::enabled() 的全部 provider（4 个）。行为正确，注释过期。

#### 12. NextMoe 登录回调线程异常退出无用户提示

src-tauri/src/backend/nextmoe_account.rs 的 listen_callback 中 Err(_) => break 后仅停止线程，前端 180 秒内只能靠 poll 超时发现。可在 break 时写入 LoginFlow.message 提升体验。

## 三、验证过且表现良好的方面

- 协议面安全：cover / userfont / screenshot 三个自定义协议都有文件名白名单（64 位 hex、UUID、数据库回查）、canonicalize + 父目录校验、符号链接拒绝、大小上限与 nosniff；CSP 只放行固定图床域名，assetProtocol.scope 为空，capability 最小化。
- 更新器：GitHub Release 校验（draft/prerelease/URL/资产唯一性/asset_id 防缓存穿透）+ 签名清单 + 版本/URL 强一致，便携版只允许手动更新，安装前用 try_* 锁住全部前台操作。
- 启动器：入口强制位于安装目录内、拒绝符号链接与安装器/卸载器、PE 校验、参数与环境变量边界校验；启动失败回写 launch_failed；监控线程 checkpoint 每 15 秒落库，异常由中断恢复路径兜底。
- 扫描导入：深度/条目/候选数量上限齐备，符号链接与重解析点全链路拒绝，fingerprint 支持幂等导入。
- 备份与迁移：ZIP 解码有 20000 条目/总大小限制、逐条目大小与 SHA-256 校验、附件类别白名单；数据库导入走"暂存 - 预览 - 确认 - 重启应用 - 校验快照 - 导入前再快照"完整链路，失败保留原库并记录错误。
- 凭据：Bangumi / Hikarinagi / NextMoe / WebDAV 密码全部入系统 Keychain（带数据目录哈希作用域），IPC 不回传 token；备份加密功能已按需求退役并给出明确迁移报错。
- 前端健壮性：refreshLibrary 有版本号与写修订号双守卫防过期覆盖；事件订阅统一 AbortSignal 清理；App 卸载时清理全部 timer 与监听；IPC 响应有严格的 request_id / schema 校验；全局无 v-html、无裸 console、无 any。

## 四、未覆盖的范围

- Windows 原生路径（启动器、进程监控、NSIS 更新、Locale Emulator / Magpie、注册表探测）仅做了源码审查与 rust:test，未在 Windows 实机验证。
- 浏览器级验证脚本（scripts/verify-*.mjs）未逐一执行，仅人工审查了改动过的 verify-startup-loading.mjs。
- 发布流水线（build-windows.mjs、package-windows.mjs、签名与 latest.json 生成）未实际跑通，仅确认了 release-update.test.mjs 的 6 个用例。
- 仓库未见 .github/ CI 配置，门禁依赖本地 pnpm check，其当前失败状态（问题 2、3）意味着合入口没有自动化拦截。

## 五、建议的处理顺序

1. 同步三处版本号到 0.4.7（问题 1）。
2. 修 watchStartupTypography 的泄漏与依赖脆弱性（问题 4）。
3. 一次性收敛 clippy 10 错与 prettier 15 文件（问题 2、3、6），恢复 pnpm check 绿灯。
4. 处理 open() 锁持有与 macOS 等待行为（问题 7），把锁层级约定写进后端文档（问题 8）。
5. 小项：启动脚本字体 fixture 可移植化（问题 5）、.vitest 产物出库（问题 9）、过期注释清理（问题 11）。

---

# 处理记录与第二轮 Review（2026-10-26）

## 一、第一轮问题处理结果

### 已修复

1. **版本号与更新链路（P1-1）**
   - `package.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.lock` 全部同步到 `0.4.7`。
   - `scripts/release-update.mjs` 新增 `readRepositoryVersion()`，生成/核验清单前强制校验四处版本完全一致。
   - `scripts/release-update.test.mjs` 新增版本一致性测试，覆盖 npm、Cargo、lock、tauri 配置任意一处漂移的情况。

2. **启动字体 watcher 泄漏（P1-4）**
   - 删除 `watchStartupTypography()` 常驻 watcher。
   - `prepareStartupTypography()` 在设置和所选字体完成后显式调用一次 `applyTypography()`；App 内仍由 `useTypography()` 负责后续响应。
   - 相关单测保持通过，且不再需要 mock watcher。

3. **Clippy / Prettier 门禁（P1-2、P1-3）**
   - 修复 `manual_is_multiple_of`、多余引用、立即解引用、`field_reassign_with_default`、`explicit_auto_deref` 等 Clippy 问题。
   - 三个 example 中的 `Config::default()` 后重赋值改为结构体初始化。
   - 执行 `pnpm format` 和 `rustfmt`，15 个 Prettier 文件全部收敛。
   - `pnpm rust:lint` 现在在 `-D warnings` 下通过。

4. **启动验证脚本字体依赖（P2-5）**
   - 移除 macOS 系统字体路径依赖。
   - 新增可再分发 fixture：`src-tauri/src/backend/fonts/tests/fixtures/startup-browser.ttf`（Silkscreen，OFL 1.1），并提交 `OFL-Silkscreen.txt` 许可证。
   - 验证脚本通过 `convertFileSrc` mock 和本地 route 提供真实 TTF 字节，可跨平台复跑。

5. **未调用数据库方法（P2-6）**
   - `refresh_game_ids()`、`commit_metadata_refresh()` 仅测试使用，改为 `#[cfg(test)]`，生产构建不再产生 dead-code，同时保留测试能力。

6. **更新页面打开锁阻塞（P2-7 / P3-10）**
   - `open()` 在取出 URL 后立即释放 `UpdateState` 锁。
   - macOS 使用 `spawn()` 启动 `/usr/bin/open`，不等待浏览器进程退出。
   - 按平台拆分 `open_external()`，移除 `allow(unreachable_code)`。

7. **锁层级约定（P2-8）**
   - 在 `Backend` 文档注释中明确：`operation_gate` 最外层，之后 `launch_lock`，再进入 save/transfer/backup/provider 锁；长网络/登录操作不得持早期锁等待。
   - 本轮未重构 HikariField 登录/下载路径，只固化约定；行为不回归。

8. **Vitest 产物跟踪（P2-9）**
   - `.gitignore` 与 `.prettierignore` 加入 `.vitest/`。
   - `git rm --cached .vitest/json/output.json`，本地报告文件保留但不再污染工作区。

9. **NextMoe 回调异常提示（P3-12）**
   - loopback listener 发生非 `WouldBlock` 错误时，立即把当前 `LoginFlow` 标记为 failed，并写入“登录服务连接异常，请重新发起授权。”，前端轮询可及时显示。

### 核对说明

- 原报告中的 `metadata_parallel` “bangumi/steam only” 注释在当前源码中不存在；实际 fixture 会启用全部已配置来源，测试断言只展示 bangumi/vndb 的优先级结果。本轮未引入误导性注释。

## 二、第二轮 Review 新发现问题与修复

### R1（P1）：启动遮罩在当前 Chromium 中实际没有标准 `backdrop-filter`

- 现象：`StartupLoading.vue` 同时声明标准和 `-webkit-backdrop-filter` 时，Tailwind/Lightning CSS 优化后只保留 `-webkit-` 版本；当前 Chromium 不识别该前缀属性，因此启动遮罩计算值为 `none`。
- 这不是脚本误报：浏览器实验确认标准属性被删除，且该规则最终只输出 `-webkit-backdrop-filter`。
- 修复：在 `src/appearance.css` 增加仅包含标准属性的 `#startup-loading-host .startup-loading` 规则，避开优化器合并/丢弃行为；该层仍受 `!important` 保护，Windows Acrylic 和 VM 渲染档下也保持模糊。
- `scripts/verify-startup-loading.mjs` 的断言改为同时读取标准与前缀计算值，避免单一属性造成误判。

### R2（P2）：原 Rust `demo.ttf` fixture 不能被浏览器 OTS 接受

- 该 400B fixture 可供 Rust `ttf-parser` 测试使用，但 Chromium FontFace 报 `maxp: Bad maxZones: 0`、`OS/2: missing required table`，导致启动浏览器验证超时。
- 修复：浏览器验证改用 Silkscreen Regular（31.5KB，OFL 1.1）并随仓库提交许可证；脚本使用文件路径 route，不把字体读成字符串。

### R3（P3）：启动验证脚本中重复/不适用的请求预检

- 原脚本先 `page.request.get('/src/stores/library.ts')` 再动态 import，preview 构建下该源码路径不存在，导致后续动态导入失败。
- 修复：移除冗余预检，直接在页面内动态导入并调用 `refreshLibrary()`；已在 Vite dev server 下验证通过。

## 三、验证结果（处理后本机实测）

| 检查项                                       | 结果                                                                                   |
| -------------------------------------------- | -------------------------------------------------------------------------------------- |
| `pnpm check`（lint + format + test + build） | 通过                                                                                   |
| Vitest                                       | 53 文件 / 298 用例通过                                                                 |
| `scripts/release-update.test.mjs`            | 7 用例通过（含新增版本一致性测试）                                                     |
| `pnpm build`                                 | 通过                                                                                   |
| `pnpm rust:check`                            | 通过                                                                                   |
| `pnpm rust:fmt`                              | 通过                                                                                   |
| `pnpm rust:lint`（`-D warnings`）            | 通过                                                                                   |
| `pnpm rust:test`                             | 526 通过 / 8 忽略                                                                      |
| `node scripts/verify-startup-loading.mjs`    | 通过：4 个启动场景覆盖数据库门控、主题、字体、玻璃层、错误重试、减少动效和后续静默刷新 |

## 四、剩余边界

- 本轮仍是 macOS 本机验证；Windows 原生 Acrylic、安装器更新、启动器/进程监控未做 Windows 实机验证。
- HikariField 登录与下载的锁路径只做了文档化约定，未做结构性重构；如后续出现实际阻塞/死锁，应按新层级拆分长网络操作。
- `.vitest/json/output.json` 已出库但仍存在于本地磁盘，属忽略文件。
