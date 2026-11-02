# 云同步专项审查报告

- 日期：2026-10-29
- 版本：NekoBox `0.6.0` 开发中
- 状态：只读审查报告；本文不改代码，也不作为发布验收结论
- 范围：跨设备游戏库同步相关模块
  - `src-tauri/src/backend/cloud_sync/`
  - `src-tauri/src/database/cloud_sync.rs`
  - `src-tauri/src/database/cloud_sync/`
  - `src/stores/cloudSync.ts`
  - `src/components/settings/LibrarySyncSettings.vue`
  - `src/types/cloudSync.ts`
  - 与云同步命令、事件、协议声明相关的集成文件
- 非范围：
  - 既有“同步盘存档”功能
  - 整库备份与恢复功能
  - 账户同步（Bangumi / Hikarinagi）
  - 真实 R2、S3、WebDAV 服务的双机实测
  - Windows 原生运行时验收
  - 与云同步无关的外观和详情页改动

## 背景与当前验证状态

云同步功能已实现以下能力：

- 支持 Cloudflare R2、通用 S3 兼容对象存储和 WebDAV。
- 同步作品资料、封面、状态评分、标签、集合、智能分组、资料设置和已结束游玩记录。
- 安装路径、启动配置、实际存档和截图保留在本机。
- 每台设备上传自己的 `UUID.json` 快照，避免设备间直接覆盖同一对象。
- 使用字段级版本、删除标记和确定性合并处理离线修改。
- 凭据保存在系统凭据库，不写入数据库或同步对象。
- 已通过 52 项云同步专项测试、Rust Clippy、前端测试、构建和本地双设备 WebDAV 端到端模拟测试。

但连续实机反馈显示，仍存在若干真实数据形态和服务兼容性问题：

1. 旧别名记录的空 `language` / `provider` 阻塞首次同步。
2. 作品简介中的换行被字符串校验误判为非法控制字符。
3. 连接测试通过后，首次封面批量上传仍可能失败，且错误提示被过度折叠。

三项均已完成代码修复与本地回归；真实 R2、S3、WebDAV 服务和原生 Windows 验收仍需单独执行。

## 重要边界

本文只描述云同步数据链路和其直接集成点，不把以下内容纳入问题归因：

- **连接测试不等价于完整同步能力。** 连接测试只验证 `.probe-UUID` 对象的 PUT、GET 和 DELETE。它可以证明基础认证、目录创建和普通对象读写可用，但不能证明所有封面对象、批量速率限制、MOVE 兼容性或配额行为。
- **本地模拟测试不等价于真实服务兼容性。** 已有测试覆盖本地 HTTP 服务器、S3 签名向量和双数据库合并，但未覆盖具体服务商的网关行为、限流窗口、配额和特殊 WebDAV 实现。
- **跨平台交叉编译不等价于原生 Windows 验收。** x64 包已在 macOS 交叉构建并通过 PE 架构和文件校验，但未在原生 Windows 上运行验证。
- **同步不是备份。** 同步合并当前共享状态；云端和本机都可能随操作变化。正式备份仍应使用既有备份功能。
- **同步不是端到端加密。** 依赖用户所选存储服务的私有性和 HTTPS 传输保护。密钥权限应限制到目标存储位置。

## P0：封面批量上传缺少限流与可诊断错误

### 问题定位

- 批量上传循环：`src-tauri/src/backend/cloud_sync/assets.rs:341`
- 单个封面上传：`src-tauri/src/backend/cloud_sync/assets.rs:286`
- 传输层状态处理：`src-tauri/src/backend/cloud_sync/transport.rs:790`
- 错误状态折叠：`src-tauri/src/backend/cloud_sync/mod.rs:1050`

### 触发路径

1. 用户保存并启用云同步。
2. 连接测试只写入并清理一个 `.probe-UUID` 对象，测试通过。
3. 正式同步开始合并数据，进入封面上传阶段。
4. `assets::upload` 对快照引用的所有封面逐个调用 `storage.put`。
5. 如果对象存储返回 `429 Too Many Requests`、`403 Forbidden`，或 WebDAV 在临时 PUT 后的 `MOVE` 阶段失败，整轮同步终止。
6. 当前状态机制会将底层错误折叠为固定短语；用户看到的可能是“无法把封面写入云端存储”或“云端拒绝访问”，无法判断是权限、限流、MOVE 兼容性还是网络中断。

### 影响

- 首次同步时封面数量最多，最容易触发服务端速率限制。
- 一次 429 后没有按 `Retry-After` 或指数退避处理，下一轮自动同步可能再次集中请求，形成反复失败。
- 上传标记只在成功 PUT 后写入，因此不会丢失本地数据；但用户无法通过当前 UI 精确定位服务端拒绝原因。
- 数据合并已提交但云端快照未发布时，本机库已经包含远端数据，云端却仍缺本机贡献，状态需要明确区分“已合并”与“已发布”。

### 证据边界

- 已确认代码路径和本地模拟测试中的失败传播。
- 未连接真实 R2/S3/WebDAV 账号，因此不能断言用户当前失败必然是 429 或 403。
- 若用户密钥只允许读取，连接测试会在 PUT 阶段失败；若权限按对象名或方法细分，连接测试也可能通过而封面上传失败。

### 建议修复

1. 保留传输层错误类别：
   - 401/403 显示账号或权限问题。
   - 429 显示请求过于频繁，并使用 `Retry-After`。
   - WebDAV MOVE 失败显示“服务可能不支持原子发布”。
2. 为封面批量上传增加服务端限流退避：
   - 尊重 `Retry-After`。
   - 无该响应头时使用指数退避。
   - 设置单轮最长等待时间，超时后保留待同步状态。
3. 增加每轮封面上传数量上限或带宽预算，剩余封面留待下轮。
4. 报告中区分“已合并远端数据”和“已发布本机快照”。

### 当前修复状态

- 封面层直接透传传输错误，401/403/404/429 保留明确类别和用户可读原因。
- 对象写入尊重 `Retry-After`，无响应头时使用有上限的指数退避。
- 封面上传和下载使用全局单轮数量、字节预算；达到预算时保留进度并在下轮继续。
- 同步报告包含 `published`、`phase`、`deferred` 和快照大小，合并未发布不会更新最近成功时间。
- WebDAV `MOVE` 失败返回专门的原子发布兼容性提示。
- 连接测试同时验证探测对象和 `cover-` 对象名形态。
- Rustfmt、Clippy、云同步专项测试、前端测试、构建和隔离 UI 回归均已通过。
- 真实服务账号和原生 Windows 运行时尚未验证。

## P0：错误映射把具体故障变成通用状态

### 问题定位

- `public_error`：`src-tauri/src/backend/cloud_sync/mod.rs:1050`
- 状态写入：`src-tauri/src/backend/cloud_sync/mod.rs:680`
- 前端自动同步错误显示：`src/components/settings/LibrarySyncSettings.vue` 中 `status.last_error` 区域

### 触发路径

1. 传输层或封面层返回具体 `ServiceError`。
2. `finish_failure` 调用 `public_error` 将其转换为固定中文短语。
3. UI 的“最近一次自动同步未完成”显示固定短语。
4. 手动保存后的首次同步错误在返回路径中可能短暂保留原始信息，但状态轮询又可能覆盖为固定短语。

### 影响

- 用户无法区分权限错误、限流、服务不支持 MOVE、远端数据损坏和普通网络失败。
- 多个不同根因显示同一种文案，导致问题只能靠继续试错定位。
- 对支持排障不友好，也不利于日志或后续遥测分类。

### 建议修复

1. `public_error` 增加 `RateLimited`、`NotFound`、`InvalidResponse` 等明确分类。
2. 状态中保存错误类别和用户可读短语，不保存密钥或响应正文。
3. UI 在手动操作失败时显示本次原始错误；自动同步状态显示持久化类别短语。
4. 对“合并成功但发布失败”增加专门状态，避免用户误以为远端已经完整。

## P1：WebDAV 原子发布依赖 MOVE，兼容性边界未声明

### 问题定位

- WebDAV PUT 临时对象并 MOVE：`src-tauri/src/backend/cloud_sync/transport.rs:412`
- 连接测试：`src-tauri/src/backend/cloud_sync/transport.rs:199`

### 触发路径

1. WebDAV 上传先 PUT 到 `.upload-UUID`。
2. 再发送 `MOVE`，带 `Destination` 与 `Overwrite: T`。
3. 某些 WebDAV 服务、网关或 NAS 实现可能：
   - 禁止 `MOVE`。
   - 不支持覆盖已有目标。
   - 对 `Destination` 头有路径要求。
   - 拒绝临时对象名或隐藏对象名。
4. 连接测试使用 `.probe-UUID`，同样会经历 PUT 与 MOVE，因此大多数不兼容会在测试阶段暴露；若服务只允许特定对象名或对覆盖行为特殊处理，仍可能在正式封面阶段失败。

### 影响

- 原子发布策略提高了安全性和一致性，但把兼容性要求从“支持 PUT”提高到“支持 PUT、MOVE、Destination、Overwrite”。
- 对坚果云、NAS、反向代理或自建 WebDAV 的适配成本更高。
- 当前 UI 未说明该要求。

### 建议

1. 文档和 UI 明确 WebDAV 需支持 MOVE 与覆盖。
2. MOVE 失败时返回专门错误：“该 WebDAV 服务可能不支持原子发布”。
3. 不建议直接降级为覆盖 PUT，除非能明确处理半上传对象和并发读取风险。

## P1：远端下载缺少全局资源预算

### 问题定位

- 设备快照数量限制：`src-tauri/src/backend/cloud_sync/mod.rs:534`
- 单个快照大小限制：`src-tauri/src/backend/cloud_sync/mod.rs:545`
- 封面下载循环：`src-tauri/src/backend/cloud_sync/assets.rs:320`
- 单个封面大小限制：`src-tauri/src/backend/cloud_sync/assets.rs:134`

### 当前限制

- 最多 10,000 个设备快照。
- 每个快照最多 64 MiB。
- 单个封面最多 8 MiB。
- S3 list 每页最多 4 MiB，分页最多 1,024 页。

### 缺口

- 理论上设备快照总下载量可达 640 GiB。
- 封面数量没有全局上限，总下载量和总磁盘写入量没有预算。
- 对误配置目录或恶意目录缺少资源放大防护。

### 影响

- 正常自用同步通常远低于该规模，但共享前缀一旦被其他工具或用户填充，可能出现长时间下载、磁盘占用和网络消耗。
- UI 缺少本轮下载预算和剩余待同步数量的明确展示。

### 建议

1. 增加每轮快照总字节数上限。
2. 增加每轮封面下载数量与总字节数上限。
3. 超出预算时返回“本轮已达到同步预算，下轮继续”，而不是失败。
4. 状态报告中显示已处理与待处理数量。

## P1：删除胜出策略缺少用户级恢复路径

### 问题定位

- 删除判定：`src-tauri/src/database/cloud_sync/model.rs:80`
- 本地捕获跳过已删除记录：`src-tauri/src/database/cloud_sync/project.rs:483`
- 删除胜出与子记录压制：`src-tauri/src/database/cloud_sync/model.rs:811`
- 删除应用：`src-tauri/src/database/cloud_sync/project.rs:552`

### 行为

- 只要记录带有 tombstone，即视为删除。
- `apply_local_changes` 对已有 tombstone 的记录直接跳过本地捕获。
- 父记录被删除时，子记录会被压制为删除，避免孤儿记录或外键失败。
- 这解决了旧快照复活问题，也让删除在并发场景下收敛。

### 边界与风险

- 如果用户误删作品，之后在本机重新建立同名或同 ID 相关数据，同步状态不会自动把旧记录恢复为活跃记录。
- 离线设备在另一台删除作品后新增游玩记录或子记录，这些子记录会被删除胜出策略压制。
- 这不是数据损坏，而是明确的 delete-wins 语义；但缺少用户可操作的“恢复已删除记录”流程。

### 建议

1. UI 文档明确：删除一旦同步，不会因旧设备上线而自动复活。
2. 后续可提供“从云端历史恢复”功能，但需要独立于当前合并状态并显式确认。
3. 对删除胜出导致的子记录压制计入冲突报告，当前已计入，但可在 UI 中解释其含义。

## P2：连接测试未覆盖所有对象名形态

### 问题定位

- 连接测试对象：`.probe-UUID`
- 快照对象：`UUID.json`
- 封面对象：`cover-<sha256>.<ext>`
- 对象名校验：`src-tauri/src/backend/cloud_sync/transport.rs:591`

### 影响

- `.probe-UUID` 可以验证基础写入、读取和删除。
- 未验证 `UUID.json` 和 `cover-*` 的真实服务行为。
- 大多数按前缀授权的 R2/S3 不会有差异；但某些 S3 兼容网关、对象策略或 WebDAV 服务可能对不同对象名有不同规则。

### 建议

1. 连接测试至少额外写入并清理一个 `cover-` 前缀测试对象。
2. 不建议额外写真实快照名，以免测试残留被其他设备误读。
3. 测试结果说明应列出已验证的对象名形态。

## P2：封面路径解析存在局部不一致

### 问题定位

- `CoverRef::parse`：`src-tauri/src/backend/cloud_sync/assets.rs:69`
- `is_valid_cover_path`：`src-tauri/src/database/cloud_sync/model.rs:301`
- `is_cover_name`：`src-tauri/src/backend/cloud_sync/transport.rs:607`

### 差异

- `CoverRef::parse` 使用 `split_once('.')`。
- 数据库模型和传输层使用 `rsplit_once('.')`。
- 对 `hash.extra.png` 这类路径，`CoverRef::parse` 会因扩展名解析失败而拒绝；其他位置可能表现为路径无效。
- 结果仍然安全，不会上传任意路径；但错误信息与解析语义不完全一致。

### 建议

统一使用最后一次点号分隔扩展名，并保持三处校验函数共享同一语义。

## P2：部分完成的同步状态可能误导用户

### 问题定位

- 合并成功但上传失败时发送完成事件：`src-tauri/src/backend/cloud_sync/mod.rs:605`
- 前端按 `uploaded >= 1` 区分成功：`src/stores/cloudSync.ts`
- 状态报告：`src-tauri/src/backend/cloud_sync/mod.rs:579`

### 行为

- 远端数据已下载并合并到本机。
- 封面或本机快照上传失败。
- 后端发送 `cloud_sync_completed` 事件以刷新前端库数据。
- 前端不把 `uploaded == 0` 的事件记为成功，但 UI 仍可能展示统计报告而未明确说明“云端尚未收到本机变更”。

### 建议

1. 报告增加 `published: boolean` 或 `phase: "merged" | "published"`。
2. UI 在合并未发布时显示“已接收云端，本机待发布”。
3. 避免把该状态计入最近成功同步时间。

## P2：快照全量序列化存在规模上限

### 问题定位

- 快照大小限制：`src-tauri/src/backend/cloud_sync/mod.rs:610`
- 快照结构：`src-tauri/src/database/cloud_sync/model.rs:113`
- 本地状态持久化：`src-tauri/src/database/cloud_sync/project.rs:68`

### 影响

- 每台设备上传完整已知合并状态，包含字段版本、tombstone 和设备名。
- 当前限制为 64 MiB，记录数为 250,000。
- 正常个人库通常远低于上限，但大量资料、集合、标签、游玩记录和版本历史可能逐步接近上限。
- 接近上限后，每次同步都会序列化和上传大对象，成本高。

### 建议

1. 报告中显示快照大小。
2. 对长期无变化记录做压缩或归档策略。
3. 后续如超限，考虑按记录类型分片，而不是简单失败。
4. 分片设计必须先明确设备快照一致性，否则会引入更多并发问题。

## 实机问题的定位结论

### 已定位并修复

1. **旧别名字段为空导致首次同步失败**
   - 根因：数据库允许旧别名 `language` / `provider` 为空；同步校验却要求非空。
   - 修复：只强制 `game_id` 与别名内容，允许旧数据的空语言和来源。
   - 回归测试：`legacy_empty_alias_language_and_provider_do_not_block_sync`。

2. **多行简介导致同步失败**
   - 根因：同步字符串校验禁止所有控制字符，而简介常包含 `\n`、`\r\n` 和制表符。
   - 修复：允许换行与制表符，继续拒绝其他控制字符。
   - 回归测试：`multiline_game_description_round_trips_through_sync`。

### 已完成定位与本地修复

1. **“无法把封面写入云端存储”**
   - 已确认该提示来自封面层对底层错误的包装。
   - 高概率根因包括：
     - R2/S3 密钥缺少写入权限。
     - 批量封面上传触发 429 限流。
     - WebDAV 不支持 MOVE 或覆盖。
     - 反向代理限制 PUT/MOVE 请求体或方法。
   - 当前缺少真实服务响应码和响应头，不能唯一归因。
   - 已保留并显示底层错误类别，并加入限流退避、单轮预算和 WebDAV MOVE 分类；真实服务验证仍需执行。

## 建议的修复顺序

1. 已完成：收尾错误透传与 429 分类修复，并完成格式化、Clippy、专项测试。
2. 已完成：为封面批量上传实现限流退避、单轮数量和字节预算。
3. 已完成：为 WebDAV MOVE 失败提供明确兼容性错误。
4. 已完成：增加部分完成状态 `merged but not published`。
5. 待执行：补充真实 R2、S3、WebDAV 各至少一次的实机验收，并记录服务商、权限和错误码。
6. 待执行：在原生 Windows x64 上验证首次同步、断网重试和双设备往返。
