# 数据统一管理审查（2026-11-02）

> 后续修复记录：本页保留修复前的审查与复现结论；当前实现与验收结果见 [权威读写收口与验收](data-layer-authority-validation-2026-11-02.md)。

结论：核心业务资料已集中存储在同一个 SQLite 数据库，并完成了大部分独立领域建模；但目前不能认定“所有正式路径均只使用唯一权威来源”。本次只审查和复现，没有修改业务代码，没有使用子代理。

## 已具备的统一管理基础

| 资料                           | 当前管理方式                                                              | 判断                                                 |
| ------------------------------ | ------------------------------------------------------------------------- | ---------------------------------------------------- |
| 游戏主体                       | `games`，由 `Database` 门面及迁移统一管理                                 | 已集中                                               |
| 外部身份、商店拥有关系         | `game_external_ids`、`game_store_ownerships`，含确认/冲突状态和约束       | 主要路径已切换，账号上传存在遗漏                     |
| 安装记录及默认安装             | `game_installations`、`game_default_installations`                        | 已独立建模                                           |
| 游玩历史、修正、运行检查点     | `play_sessions`、`play_session_corrections`、`play_session_runtime`       | 已独立建模；运行检查点在完整备份中先冻结成已结束会话 |
| 个人状态                       | `game_player_state`                                                       | 新表已使用，旧列兼容投影存在一致性遗漏               |
| 来源元数据、人工覆盖、来源策略 | `metadata_records`、`metadata_overrides`、`game_metadata_policies`        | 主要路径已分离；旧 setting 名称由兼容适配器转入新表  |
| 分类、标签、收藏夹             | `tags`、`game_tags`、`collections`、`collection_members`、`smart_filters` | 已集中                                               |
| 自定义字段                     | `custom_field_definitions`、`game_custom_field_values`                    | 已独立建模，接入查询、备份和同步                     |
| 资源                           | `assets`、实体哈希引用、`AssetStore`，保留旧目录兼容                      | 文件与数据库协同管理，非全部二进制入库               |
| 设置、凭据、恢复日志           | 类型化设置仍在数据库；凭据在系统凭据库；恢复日志在数据库替换范围之外      | 这些边界合理，不构成资料库分裂                       |

当前 schema 为 v6，`DOMAIN_TABLES` 管理 27 张业务表。正式后端打开 `galgame-manager.sqlite3`，并为同一数据目录建立 AssetStore。完整备份有 15 类范围，游戏库导出有 10 类范围；数据库逻辑备份有意排除可重建缓存及不可直接重放的运行状态。

## [P1] 账号上传绕过已确认的外部身份

位置：`src-tauri/src/database/account_sync.rs:12`；正式调用方为 `src-tauri/src/backend/account_sync.rs:178`。

`account_sync_games` 仍从 `metadata_records.remote_id` 按游戏分组取得上传目标，没有查询 `game_external_ids`，也不检查 `binding_status='confirmed'`。这与 `external_ids.rs` 明确声明的“旧 remote_id 只作为兼容证据”不一致。

复现：元数据保留 Bangumi 42 的来源证据，但其新身份记录为 conflict、已确认身份数量为 0，正式候选查询仍返回 `g:42`。历史重复身份迁移后的多作品可能因此同时向同一个远端条目上传状态和评分。

应改为从新身份模型选取已确认的规范 ID，跳过冲突身份。补充“有旧来源证据但无 confirmed 身份时不能进入账号上传”的回归测试。

## [P1] 个人状态新表与旧列读取仍可能分叉

位置：`src-tauri/src/database/activity.rs:117`、`src-tauri/src/database/application_backup.rs:680`、`src-tauri/migrations/0004_domain_state.up.sql:391`。

详情与列表优先读取 `game_player_state`，但活动统计中的完成数量仍读取 `games.status`。迁移中的兼容触发器只负责 `games` 更新后回写新表，没有反向维护旧列。

正式选择性恢复允许只选择 `domain_state`，通用恢复循环可以直接插入/更新 `game_player_state`，没有相应重建 `games` 的个人状态旧列。完整恢复同时携带旧列时通常不会暴露此问题，单独恢复领域状态会产生差异。

用真实 schema 及正式统计 SQL 复现：新表状态为 completed，旧列仍为 not_started；详情应显示已完成，而活动统计的完成数量为 0。

应让统计统一读取新表，或在每条领域状态写入/恢复路径中事务性维护兼容投影。补充“只恢复 domain_state 后，详情、筛选、活动统计一致”的回归测试。不能仅依赖普通编辑和云同步目前恰好同时更新两份列。

## 架构收口项

`src/stores/library.ts:77` 仍通过 `libraryWrites` 命令名称集合驱动缓存刷新。当前已覆盖新增字段命令，但方案中统一领域变更通知的目标尚未完成。这是维护边界上的收口项，不是本次已复现的数据持久化错误。

资源仍保留部分旧路径，设置中仍有字体目录和背景构图等类型化 JSON。它们可以作为兼容和配置设计保留，不应仅凭“还有文件或 JSON”判定数据库没有统一。判断重点是实体身份、引用、权威读写及备份范围是否一致。

## 本次验证方法与边界

使用项目实际六份迁移 SQL、项目已编译的 bundled rusqlite，在临时内存数据库中运行上述正式查询。复现结果：

```text
player_state_status=completed legacy_games_status=not_started activity_completed_count=0
confirmed_identity_count=0 account_upload_candidate=g:42
```

这属于真实 schema 与正式 SQL 的隔离复现，不是完整 IPC/真实账号上传测试。没有访问真实资料库、凭据或云服务。复现源码和输出在 [审查证据目录](validation/data-layer-unification-review-2026-11-02/)。

此前完整测试的 687 通过、8 忽略及严格 lint 通过仍是有效的既有证据，但没有覆盖本次发现的这两项边界，不能代替“唯一权威来源”的架构验收。两项 P1 收口前，本次结论为：集中存储已具备，领域统一管理尚未完全通过。
