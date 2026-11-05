# 补充资料统一管理验收审查（2026-11-02）

结论：**未通过完成验收**。本次新增了 schema v8 的三张表、asset_refs 引用以及部分逻辑备份/流式附件支持，但尚未接通人物和评分的正式读写、媒体下载、本地展示、旧缓存迁移及云同步。不能把“新表和备份样本通过”视为“已获取资料可断网备份、恢复、跨设备查看”。

本轮仅审查和隔离验证，没有实现修复，没有使用子代理或访问真实用户数据库、账号与云服务。

## P1：正式入口没有读写新快照，恢复的数据无法供现有详情使用

`src-tauri/src/backend/catalog_community.rs:188` 仍按 character-sheet 缓存键读取 metadata_cache，未读取 supplemental_snapshots；缓存不存在便调用来源接口。catalog_story、kun_ratings、hikarinagi_rates 同样没有接入新表。全项目新增表的业务引用集中在迁移、备份代码及人工 SQL 测试，没有相应仓储或旧缓存转换入口。

影响：日常获取的人物/评分不会进入新备份表；即使人工构造新表并恢复，人物详情仍会查询旧缓存或联网，无法达成断网恢复。需要先完成统一仓储、旧缓存转换及现有 IPC 的适配，再做真实页面端到端验收。

## P1：人物图片仍为远程 URL，没有接入本地资产展示

`src/services/catalogStory.ts:25` 的 catalogImage 仍返回来源站 HTTPS 地址；`src/components/CatalogStoryPanel.vue:210` 将其直接赋给 img.src。头像、立绘和关联作品图片均沿用这一逻辑。lib.rs 没有新增媒体协议，也没有为这些图片建立下载、AssetStore 发布和媒体引用的正式生产路径。

影响：断网或来源图片失效后不能保证显示；将 supplemental_media_refs 插入测试数据库并不能证明界面图片已经落盘。需将来源图真正下载并验证为受管资产，让页面只使用对应本地 URL，缺失时显式展示未就绪。

## P1：云同步未覆盖新快照及人物资产

`src-tauri/src/backend/cloud_sync/assets.rs:245` 仍只遍历 snapshot.cover_paths() 并按 CoverRef 解析。核心 cloud_sync 模型、捕获/合并及传输层没有 supplemental 扩展协议或这些新表的接入。

影响：即使本机人工写入新资料并成功备份，它们也不会随当前同步到达另一设备；任务书 A08/A09/A12/A15 的目标尚未实现。需要补齐扩展记录、兼容命名空间和非封面资产通道，而非只增加备份附件类别。

## P1：增加新分类后，旧完整备份不再被识别为全量替换

`src-tauri/src/backend/application_backup.rs:22` 和 `:35` 将 supplemental_data 加入 EXPORT_CATEGORIES / FULL_BACKUP_CATEGORIES；但 `src-tauri/src/database/application_backup.rs:658` 仍要求传入分类包含当前常量的每一项，才将 full / library_replace 设为 true。

旧版本的完整备份和游戏库导出没有 supplemental_data，因而在恢复时被误判为选择性恢复，跳过 games/game_installations/save_profiles 的全量删除分支。目标库独有作品会残留，其他已选领域表却按恢复规则被替换，造成恢复语义不一致。

已用实际 restore_application_data 调用进行隔离探针：备份内一部作品，目标库另有一部独有作品，按旧版完整备份的 15 类范围恢复。预期完整替换后为 1 部，当前得到 2 部。探针源码和运行日志保存在验证目录。

修复应区分包模式、来源格式及用户实际选择范围，显式兼容历史完整分类集合，不能仅依赖“是否包含当前最新版全部分类”。回归还应确认旧包恢复不会因重建游戏行而删除仍需保留的补充资料关联。

## 其他未接入项目

- src/types/backup.ts 的分类选项未加入 supplemental_data，界面无法正常配置该分类；前后端分类定义不一致。
- 流式备份格式仍为 v2；新增表/分类的旧读取器兼容策略未交付。
- 未发现本人评论的账号隔离只读快照、离线准备能力、媒体就绪 DTO 或 A01–A18 逐项验收记录。

## 验证结果及边界

`pnpm rust:test supplemental` 的 3 项新增测试通过：逻辑表往返、metadata 恢复保留独立快照、流式备份收集已登记附件。这些测试先通过 SQL 插入快照和媒体，覆盖的是备份基础机制，不覆盖来源获取、实际人物 UI、离线恢复读取或跨设备同步。

旧完整备份恢复探针调用真实数据库方法和当前迁移，使用内存数据库，不是完整旧版加密归档包或原生 Windows 的运行测试。探针确认的是当前分类判定与逻辑恢复的回归。

本轮未运行全量发布验收或真实云服务测试；没有证据可将任务书的全链路要求判为通过。

验证材料：[审查目录](validation/supplemental-review-2026-11-02/)。建议交回执行方继续完成 T1/T3 的兼容和实际闭包，再补 T2/T4/T5，最后按 T6 提交端到端证据。
