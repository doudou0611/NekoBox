# 统一数据层重构：暂停与失败留档

日期：2026-11-02。以下为暂停时的历史状态；后续已直接修复并通过回归，见 [续作修复与验证](data-layer-fix-validation-2026-11-02.md)。

用户最后指令：“记录失败的部分留档，结束流程改日再做”。六个实施代理已停止并关闭，主代理启动的临时服务器已停止。业务改动保留在当前工作区，未创建提交。

## 最后一次完整验收

| 项目               | 实际结果                                                                           | 证据                                                                             |
| ------------------ | ---------------------------------------------------------------------------------- | -------------------------------------------------------------------------------- |
| 实施前 Rust 基线   | 592 通过，8 忽略                                                                   | 实施任务单                                                                       |
| 最后完整 Rust 测试 | 共 693 项：663 通过、22 失败、8 原有忽略；65.07 秒，先前两处备份锁死已消失         | [完整日志](validation/data-layer-2026-11-02/rust-tests-last-complete.log)        |
| 前端完整检查       | 54 文件、301 项测试通过，lint、格式、类型检查与生产构建通过                        | [日志](validation/data-layer-2026-11-02/frontend-check-passed.log)               |
| 浏览器操作流程     | 游戏库导出/完整备份、旧数据库导入、存档同步、资料库同步四项通过；使用隔离 IPC mock | 同目录 ui-*-passed.log                                                           |
| Rust 格式检查      | 第二轮统一检查通过；停止前追加改动未再全量复检                                     | [日志](validation/data-layer-2026-11-02/rust-format-passed.log)                  |
| 严格 Clippy        | 较早代理检查有 10 项错误，已退回修复；主代理最终统一检查尚未运行，不能记为通过     | [较早日志](validation/data-layer-2026-11-02/clippy-worker-earlier-not-final.log) |

22 项是最后一次完整运行的失败清单。此后部分修复已落盘，但用户停止时尚未再次统一编译验收。因此不能把 22 当作当前源码的精确剩余失败数，也不能把代理修复报告算作通过。

## 重点待处理问题

- 当前 schema 快照恢复后，显式解绑的外部身份复活：预期 0，实际 2。
- 元数据刷新应保留的简介、标签丢失，多行简介同步后变成 NULL；人工内容进入了不应发送它的翻译请求。
- 旧 v1/v2 同步载荷适配后仍缺少必填字段；后续三个后端同步失败是测试锁 PoisonError，需先修复首个失败，不能吞锁错误绕过。
- 截图和历史存档带出了 `asset_sha256`，却在未额外选择底层 assets 类别时缺少必要资产行。导出、subset、恢复需要一致的资源依赖闭包，同时保持未选资源不被带出，不能读取 live DB 绕过快照一致性。
- 旧 schema fixture 插入了尚不存在的 `device_id` 列；HF 标题、歧义导入、分页顺序及并行测试同步仍需核查。
- 新截图协议测试原先返回 403 而非 200。代理随后确认 fixture 修改原始路径触发了清除资产绑定的触发器，已修改 setup；这项后续改动尚未独立复验。

`metadata_parallel` 的重叠执行测试在全量中失败，但相同二进制单独执行通过，证据见 [隔离日志](validation/data-layer-2026-11-02/metadata-parallel-isolated-passed.log)。应核查同步和负载，不直接删除重叠/投影发布断言。

额外源码审查问题：`current_device_id` 在首次建立 `cloud_sync.device` 后可能从 `legacy-local` 变成 UUID，导致重扫同一路径时漏掉旧安装并撞路径唯一约束。停止前已分派 Euler，尚未独立验收。下次需验证“先导入安装，再首次建立云身份，再重扫”，安装 ID、历史和默认启动语义必须保留。

## 源码状态与续做位置

- [最后验收时的源码哈希](validation/data-layer-2026-11-02/source-hashes-last-tested.json)
- [停止时的源码哈希](validation/data-layer-2026-11-02/source-hashes-at-stop.json)
- [验收后发生变化的文件](validation/data-layer-2026-11-02/source-delta-since-last-test.json)
- [机器可读失败索引](validation/data-layer-2026-11-02/failure-index.json)

日志已复制到项目目录，不依赖 `/tmp`。最后一次测试后追加的源码变更全部视为未经验收。原有未提交样式和其他改动必须保留，不得 reset、stash、restore 或改写旧迁移。

继续沿用用户要求：业务实现由 `workbuddy/deepseek-v4.1-flash` 完成，主代理计划、协调、审阅和独立验收。代理已关闭，下次需重新分派。详细要求见 [实施任务单](data-layer-implementation-tasks.md) 与 [重构方案](data-layer-refactor-plan.md)。

此前的文件分工：

- Plato：外部身份、prepared import、HF 数据库路径和 WebDAV。
- Euler：领域状态、元数据投影、安装、游玩、筛选及获准的 backend fixture。
- Carver：公共集成、迁移注册、Data 导出/恢复、恢复日志、快照传输与后端同步。
- Epicurus：数据库同步 v3 和旧版本适配。
- Beauvoir：AssetStore、资源登记、写入口、截图读取及协议。
- Ampere：流式 ZIP、磁盘备份载荷、受管资源捕获及三个 UI 验收脚本。

下次先查看最后验收后的变更，完成上述数据回归与依赖闭包修复，然后暂停各 owner 写入，由主代理串行运行 `pnpm rust:test`、`pnpm rust:lint`、`pnpm rust:fmt`。前端检查避免和重型 Rust 编译并行，按实际改动复验界面流程。保留行为断言，不通过删测试、吞错误或放松数据约束消除失败。

## 已完成的隔离存储验证

4 GiB + 64 KiB 的稀疏零字节附件已完成写包、内置校验和额外一次完整 SHA-256 校验。峰值常驻内存为 3,424,256 字节，约 3.27 MiB。实际压缩包为 4,174,726 字节，约 3.98 MiB，因此证明的是单附件展开大小越过 4 GiB 和流式内存表现，并非压缩包本身超过 2 GiB 的实测。

该项使用隔离存储程序与 debug 依赖，耗时 763.24 秒；目录守卫和错误封装使用测试替身。它不代表完整应用内存、Release 速度、真实资料库或原生 Windows 恢复结果。[压测日志](validation/data-layer-2026-11-02/streaming-4gib-isolated-passed.log)。同目录保留了测试源码，重跑前需调整临时绝对路径和本地依赖位置。

本轮没有真实云服务与原生 Windows 恢复的验收证据。

## 最后完整运行的 22 项失败

1. [backend::app_settings::tests::store_titles_survive_language_settings_scraping_updates_and_reopen](validation/data-layer-2026-11-02/failures/backend__app_settings__tests__store_titles_survive_language_settings_scraping_updates_and_reopen.log)
2. [backend::application_backup::streaming::tests::managed_save_snapshot_archive_is_used_after_original_zip_is_removed](validation/data-layer-2026-11-02/failures/backend__application_backup__streaming__tests__managed_save_snapshot_archive_is_used_after_original_zip_is_removed.log)
3. [backend::application_backup::streaming::tests::managed_screenshot_roundtrip_survives_removed_external_original](validation/data-layer-2026-11-02/failures/backend__application_backup__streaming__tests__managed_screenshot_roundtrip_survives_removed_external_original.log)
4. [backend::application_backup::tests::actual_saves_and_screenshots_restore_without_the_original_game_files](validation/data-layer-2026-11-02/failures/backend__application_backup__tests__actual_saves_and_screenshots_restore_without_the_original_game_files.log)
5. [backend::cloud_sync::e2e_tests::legacy_and_v3_device_objects_are_merged_together_and_old_object_is_retained](validation/data-layer-2026-11-02/failures/backend__cloud_sync__e2e_tests__legacy_and_v3_device_objects_are_merged_together_and_old_object_is_retained.log)
6. [backend::cloud_sync::e2e_tests::one_production_task_finishes_more_than_128_originals_and_repeats_without_uploads](validation/data-layer-2026-11-02/failures/backend__cloud_sync__e2e_tests__one_production_task_finishes_more_than_128_originals_and_repeats_without_uploads.log)
7. [backend::cloud_sync::e2e_tests::snapshot_publication_failure_is_queued_and_retry_clears_it](validation/data-layer-2026-11-02/failures/backend__cloud_sync__e2e_tests__snapshot_publication_failure_is_queued_and_retry_clears_it.log)
8. [backend::cloud_sync::e2e_tests::webdav_two_backends_merge_playtime_rating_cover_and_converge_idempotently](validation/data-layer-2026-11-02/failures/backend__cloud_sync__e2e_tests__webdav_two_backends_merge_playtime_rating_cover_and_converge_idempotently.log)
9. [backend::metadata_parallel::tests::workers_overlap_and_only_merge_publishes_priority_selected_fields](validation/data-layer-2026-11-02/failures/backend__metadata_parallel__tests__workers_overlap_and_only_merge_publishes_priority_selected_fields.log)
10. [backend::metadata_refresh::tests::refresh_uses_task_order_preserves_excluded_fields_and_applies_single_source_to_steam_games](validation/data-layer-2026-11-02/failures/backend__metadata_refresh__tests__refresh_uses_task_order_preserves_excluded_fields_and_applies_single_source_to_steam_games.log)
11. [backend::metadata_sources::tests::manual_identity_preserves_mixed_field_orders_and_excluded_groups](validation/data-layer-2026-11-02/failures/backend__metadata_sources__tests__manual_identity_preserves_mixed_field_orders_and_excluded_groups.log)
12. [backend::metadata_sources::tests::scraper_confirmation_cannot_detach_owned_store_metadata_on_title_variations](validation/data-layer-2026-11-02/failures/backend__metadata_sources__tests__scraper_confirmation_cannot_detach_owned_store_metadata_on_title_variations.log)
13. [backend::personal::tests::protocol_uses_bound_asset_but_rejects_unbound_external_source](validation/data-layer-2026-11-02/failures/backend__personal__tests__protocol_uses_bound_asset_but_rejects_unbound_external_source.log)
14. [backend::translation::tests::manual_translation_rejects_invalid_selection_and_preserves_manual_content](validation/data-layer-2026-11-02/failures/backend__translation__tests__manual_translation_rejects_invalid_selection_and_preserves_manual_content.log)
15. [database::application_backup::tests::portable_restore_replaces_other_machine_and_keeps_hf_identity_and_playtime](validation/data-layer-2026-11-02/failures/database__application_backup__tests__portable_restore_replaces_other_machine_and_keeps_hf_identity_and_playtime.log)
16. [database::cloud_sync::tests::deleting_game_with_open_session_is_deferred_without_partial_merge](validation/data-layer-2026-11-02/failures/database__cloud_sync__tests__deleting_game_with_open_session_is_deferred_without_partial_merge.log)
17. [database::cloud_sync::tests::multiline_game_description_round_trips_through_sync](validation/data-layer-2026-11-02/failures/database__cloud_sync__tests__multiline_game_description_round_trips_through_sync.log)
18. [database::cloud_sync::tests::smart_filter_tag_ids_round_trip_to_the_receiving_device_local_tag_id](validation/data-layer-2026-11-02/failures/database__cloud_sync__tests__smart_filter_tag_ids_round_trip_to_the_receiving_device_local_tag_id.log)
19. [database::installation_versions::tests::different_catalog_ids_with_same_title_remain_separate](validation/data-layer-2026-11-02/failures/database__installation_versions__tests__different_catalog_ids_with_same_title_remain_separate.log)
20. [database::library::custom_field_filter_tests::typed_custom_field_filters_share_count_and_pagination_sql](validation/data-layer-2026-11-02/failures/database__library__custom_field_filter_tests__typed_custom_field_filters_share_count_and_pagination_sql.log)
21. [database::tests::legacy_schema_upgrade_removes_retired_table_and_preserves_sessions_and_other_records](validation/data-layer-2026-11-02/failures/database__tests__legacy_schema_upgrade_removes_retired_table_and_preserves_sessions_and_other_records.log)
22. [database::transfer::tests::current_schema_import_keeps_explicit_unbinds_authoritative](validation/data-layer-2026-11-02/failures/database__transfer__tests__current_schema_import_keeps_explicit_unbinds_authoritative.log)
