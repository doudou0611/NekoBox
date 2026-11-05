<script setup lang="ts">
import { formatPath } from '../services/pathDisplay';
import PathInput from './PathInput.vue';
import SettingsSection from './settings/SettingsSection.vue';
import PreviewIcon from './preview/PreviewIcon.vue';
import DatabaseTransfer from './DatabaseTransfer.vue';
import { computed, onMounted, reactive, ref, onUnmounted } from 'vue';
import { open } from '@tauri-apps/plugin-dialog';
import { api, desktop, errorText, notify } from '../stores/library';
import { preview } from '../preview/store';
import { createOperation, updateOperation } from '../stores/operations';
import {
  BACKUP_CATEGORIES,
  RESTORE_CATEGORIES,
  type BackupConfig,
  type BackupMode,
  type ApplicationBackup as Backup,
  type BackupStatus,
  type ApplicationRestorePreview,
} from '../types/backup';
import SettingsChecklist from './settings/SettingsChecklist.vue';
import SettingsSwitch from './settings/SettingsSwitch.vue';
import { cloudSaveRoot, loadCloudSaveRoot } from '../stores/cloudSaves';
const config = reactive<BackupConfig>({
  categories: BACKUP_CATEGORIES.map((v) => v.value),
  directory: '',
  automatic: false,
  automatic_destination: 'local',
  automatic_directory: '',
  on_startup: false,
  on_game_exit: false,
  interval_minutes: 0,
  retention: 10,
  max_archive_gib: 64,
  upload_local: false,
  mode: 'full_backup',
  webdav_url: '',
  webdav_directory: '',
  webdav_username: '',
});
const webdavPassword = ref('');
const hasWebdavPassword = ref(false);
const history = ref<Backup[]>([]);
const remote = ref<{ file_name: string }[]>([]);
const restore = ref<ApplicationRestorePreview | null>(null);
const restoreCategories = ref<string[]>([]);
const destinations = reactive<Record<string, string>>({});
const busy = ref(false);
const loaded = ref(!desktop);
const error = ref('');
const state = ref<BackupStatus | null>(null);
const resultMessage = ref('');
const legacyPending = ref(false);
const restoreOptions = computed(() =>
  RESTORE_CATEGORIES.filter((v) => restore.value?.categories.includes(v.value)),
);
const fullLibraryRestore = computed(
  () => restore.value?.mode === 'full_backup',
);
const disabled = computed(
  () => !desktop || !loaded.value || busy.value || !!state.value?.running,
);
let timer: ReturnType<typeof setInterval> | undefined;
const cloudLabels: Record<string, string> = {
  uploading: '正在上传',
  downloading: '正在下载',
  uploaded: '上传完成',
  downloaded: '下载完成',
  failed: '操作失败',
};
const date = (value: string) => new Date(value).toLocaleString('zh-CN');
const size = (value: number) => {
  if (value < 1024) return `${value} B`;
  if (value < 1024 ** 2) return `${(value / 1024).toFixed(1)} KiB`;
  if (value < 1024 ** 3) return `${(value / 1024 ** 2).toFixed(1)} MiB`;
  return `${(value / 1024 ** 3).toFixed(1)} GiB`;
};
async function load() {
  if (!desktop) return;
  try {
    const value = await api('get_backup_settings', {});
    const { has_webdav_password, ...settings } = value;
    Object.assign(config, settings);
    config.categories = BACKUP_CATEGORIES.map((v) => v.value);
    hasWebdavPassword.value = has_webdav_password;
    loaded.value = true;
    history.value = await api('list_application_backups', {});
    state.value = await api('get_application_backup_status', {});
    await loadCloudSaveRoot();
  } catch (e) {
    error.value = errorText(e);
  }
}
let pollCount = 0;
onMounted(() => {
  void load();
  if (desktop)
    timer = setInterval(() => {
      void api('get_application_backup_status', {})
        .then(async (next) => {
          const changed =
            next.last_backup?.backup_id !== state.value?.last_backup?.backup_id;
          state.value = next;
          if (
            !busy.value &&
            !next.running &&
            (changed || ++pollCount % 5 === 0)
          ) {
            history.value = await api('list_application_backups', {});
          }
        })
        .catch(() => {});
    }, 3000);
});
onUnmounted(() => clearInterval(timer));
async function run<T>(
  title: string,
  action: () => Promise<T>,
): Promise<T | undefined> {
  if (disabled.value) return;
  busy.value = true;
  error.value = '';
  const operation = createOperation(title, 'sync');
  updateOperation(operation.id, { status: 'running', message: title });
  try {
    const result = await action();
    updateOperation(operation.id, {
      status: 'completed',
      message: '操作已完成',
    });
    return result;
  } catch (e) {
    error.value = errorText(e);
    updateOperation(operation.id, { status: 'failed', message: error.value });
  } finally {
    busy.value = false;
    if (desktop)
      void api('get_application_backup_status', {})
        .then((s) => (state.value = s))
        .catch(() => {});
  }
}
async function chooseDirectory(automatic = false) {
  const path = await open({
    directory: true,
    multiple: false,
    title: automatic ? '选择自动导出保存目录' : '选择导出保存目录',
  });
  if (typeof path === 'string') {
    if (automatic) config.automatic_directory = path;
    else config.directory = path;
  }
}
async function save() {
  const action = async () => {
    const result = await run('保存备份与云端配置', () =>
      api('save_backup_settings', {
        ...config,
        categories: [...config.categories],
        upload_local: config.automatic_destination === 'webdav',
        webdav_password: webdavPassword.value || null,
        confirmed_cleanup: true,
      }),
    );
    if (result) {
      hasWebdavPassword.value = result.has_webdav_password;
      webdavPassword.value = '';
      notify('备份配置已保存。');
    }
  };
  if (config.automatic)
    preview.dialog = {
      title: '启用自动备份与保留策略？',
      description: `新自动备份完整生成后，超出 ${config.retention} 份的旧自动包会被清理。手动包和云端包保留。`,
      confirm_label: '保存并启用',
      action: () => void action(),
    };
  else await action();
}
async function create(mode: BackupMode) {
  const result = await run(
    mode === 'full_backup' ? '创建完整备份' : '导出游戏库数据',
    () =>
      api('create_application_backup', {
        directory: config.directory,
        mode,
      }),
  );
  if (result) {
    resultMessage.value = `${mode === 'full_backup' ? '完整备份' : '游戏库导出'}已保存：${formatPath(result.path)}`;
    history.value = await api('list_application_backups', {});
  }
}
async function openRestore(path?: string) {
  let value = path;
  if (!value) {
    const chosen = await open({
      multiple: false,
      title: '选择 Windows / iOS 通用备份包',
      filters: [
        { name: 'NekoBox 备份（Windows / iOS）', extensions: ['gmbak'] },
      ],
    });
    if (typeof chosen !== 'string') return;
    value = chosen;
  }
  const result = await run('校验软件备份包', () =>
    api('preview_application_restore', {
      path: value!,
    }),
  );
  if (result) {
    restore.value = result;
    restoreCategories.value = [...result.categories];
    Object.keys(destinations).forEach((k) => delete destinations[k]);
    Object.assign(destinations, result.save_paths);
  }
}
async function confirmRestore() {
  const value = restore.value;
  if (!value) return;
  preview.dialog = {
    title: '重启时恢复所选内容？',
    description: `备份包含 ${value.game_count} 部游戏。恢复将替换所选类别，保留未选类别；重启前先结束游戏。实际存档恢复只写入此页面确认的目录，并保留恢复前安全副本。`,
    confirm_label: '确认，重启时恢复',
    action: () => {
      void run('安排重启恢复', () =>
        api('confirm_application_restore', {
          preview_id: value.preview_id,
          confirmation_token: value.confirmation_token,
          confirmed: true,
          categories: [...restoreCategories.value],
          save_destinations: { ...destinations },
        }),
      ).then((result) => {
        if (result) {
          restore.value = null;
          notify('恢复已安排，请结束游戏后重新启动软件。');
        }
      });
    },
  };
}
async function cloudList() {
  const result = await run('读取云端备份列表', () =>
    api('list_webdav_backups', {}),
  );
  if (result) remote.value = result;
}
async function cloudTest() {
  const result = await run('测试 WebDAV 连接', () => api('test_webdav', {}));
  if (result) notify('WebDAV 目录与列表访问成功。');
}
async function upload(item: Backup) {
  const result = await run('上传本地备份', () =>
    api('upload_webdav_backup', { backup_id: item.backup_id }),
  );
  if (result) notify('备份已上传到云端。');
}
function deleteBackup(item: Backup) {
  if (disabled.value || restore.value || state.value?.pending_restore) return;
  preview.dialog = {
    title: '删除这份本地备份？',
    description: `备份时间：${date(item.created_at)}。本地文件：${formatPath(item.path)}。确认后将备份包移入该目录的 .trash 回收目录，并从列表移除。云端副本、游戏文件及当前存档保留。`,
    confirm_label: '确认删除备份',
    action: () => {
      if (disabled.value || restore.value || state.value?.pending_restore)
        return;
      void run('删除本地备份', async () => {
        const result = await api('delete_application_backup', {
          backup_id: item.backup_id,
          path: item.path,
          confirmed: true,
        });
        history.value = history.value.filter((v) => v.path !== item.path);
        resultMessage.value = `备份已移入回收目录：${formatPath(result.trash_path)}`;
        notify('本地备份已删除，文件保留在回收目录。');
        return result;
      });
    },
  };
}
async function download(file_name: string) {
  const result = await run('下载并校验云备份', () =>
    api('download_webdav_backup', {
      file_name,
    }),
  );
  if (result) {
    resultMessage.value = `云备份已下载：${formatPath(result.path)}`;
    history.value = await api('list_application_backups', {});
    await openRestore(result.path);
  }
}
</script>
<template>
  <SettingsSection
    title="数据导出与恢复"
    description="将游戏库与珍藏的记录一起带走，一份文件即可备份或迁移。"
  >
    <article
      class="settings-card export-workspace"
      :aria-busy="busy || state?.running"
    >
      <div class="export-hero">
        <div class="export-emblem"><PreviewIcon name="tray" :size="30" /></div>
        <div class="export-heading">
          <span class="export-eyebrow">你的游戏库 · 随时珍藏</span>
          <h4>选择适合用途的导出方式</h4>
          <p>
            游戏库 .gmbak 可在 Windows 与 iOS 间迁移，也可直接导入 iOS
            导出的通用备份。完整备份用于重装与故障恢复。
          </p>
        </div>
        <span class="export-format">.gmbak</span>
      </div>
      <div class="export-controls">
        <label class="preference-field"
          >导出保存目录
          <div class="preference-path">
            <PathInput
              v-model="config.directory"
              placeholder="留空使用软件 data/application-backups"
              :disabled="busy"
            /><button
              class="secondary-button"
              :disabled="disabled"
              @click="chooseDirectory()"
            >
              选择目录
            </button>
          </div></label
        >
        <div class="preference-actions export-control-actions">
          <button
            class="primary-button"
            :disabled="disabled"
            @click="create('library_export')"
          >
            <PreviewIcon name="download" :size="18" />
            {{ busy || state?.running ? '正在处理…' : '导出游戏库' }}</button
          ><button
            class="secondary-button"
            :disabled="disabled"
            @click="create('full_backup')"
          >
            创建完整备份</button
          ><button
            class="secondary-button"
            :disabled="disabled"
            @click="openRestore()"
          >
            导入并预览恢复
          </button>
        </div>
      </div>
      <p class="settings-note">
        游戏库导出包含库内事实、分类、自定义字段、封面与可移植偏好，不包含安装路径、原图截图、字体缓存或存档文件。完整备份另含设备配置、字体、截图、当前存档和历史存档；两者都不包含游戏程序或登录凭据。
      </p>
      <p v-if="!desktop" class="settings-note">
        在桌面软件中可创建、校验与恢复真实备份。
      </p>
      <Transition name="export-feedback">
        <p
          v-if="resultMessage"
          class="settings-note settings-backup-path"
          role="status"
        >
          {{ resultMessage }}
        </p>
      </Transition>
      <p v-if="state?.message" class="settings-note" aria-live="polite">
        {{ state.message }}
      </p>
      <p v-if="error" class="settings-error" role="alert">{{ error }}</p>
      <div v-if="state?.pending_restore" class="settings-backup-item">
        <div>
          <strong>恢复已安排</strong
          ><small>结束游戏并重启软件后应用所选内容。</small>
        </div>
        <button
          class="secondary-button"
          :disabled="disabled"
          @click="
            run('取消待恢复任务', () => api('cancel_application_restore', {}))
          "
        >
          取消待恢复
        </button>
      </div>
      <div class="export-history-heading">
        <h4>已保存的备份</h4>
        <span>{{ history.length }} 份</span>
      </div>
      <p v-if="!history.length" class="export-empty">
        每一次珍藏，都是游戏旅程的一个书签。导出后会显示在这里。
      </p>
      <TransitionGroup
        name="export-history"
        tag="div"
        class="settings-backup-history"
      >
        <div
          v-for="item in history.slice(0, 20)"
          :key="item.path"
          class="settings-backup-item"
        >
          <div>
            <strong>{{ date(item.created_at) }}</strong
            ><small
              >{{
                item.reason === 'manual'
                  ? '手动导出'
                  : item.reason === 'cloud_download'
                    ? '云端下载'
                    : '自动导出'
              }}
              · {{ size(item.size_bytes) }} · 展开
              {{ size(item.total_bytes) }} / {{ item.file_count }} 个文件 ·
              {{
                item.encrypted
                  ? '旧版文件'
                  : item.mode === 'full_backup'
                    ? '完整备份'
                    : '游戏库导出'
              }}</small
            >
          </div>
          <div class="preference-actions preference-actions-inline">
            <button
              class="secondary-button"
              :disabled="disabled"
              @click="openRestore(item.path)"
            >
              恢复预览</button
            ><button
              class="secondary-button"
              :disabled="disabled || !config.webdav_url"
              @click="upload(item)"
            >
              上传云端
            </button>
            <button
              class="secondary-button settings-backup-delete"
              :disabled="disabled || !!restore || !!state?.pending_restore"
              :aria-label="`删除 ${date(item.created_at)} 的本地备份`"
              :title="
                restore || state?.pending_restore
                  ? '请先关闭恢复预览或取消待恢复任务'
                  : '删除本地备份，云端副本保留'
              "
              @click="deleteBackup(item)"
            >
              删除
            </button>
          </div>
        </div>
      </TransitionGroup>
      <details v-if="desktop" class="export-legacy" :open="legacyPending">
        <summary>导入旧版数据库快照</summary>
        <DatabaseTransfer
          :disabled="disabled || !!restore || !!state?.pending_restore"
          @pending="legacyPending = $event"
        />
      </details>
    </article>
  </SettingsSection>
  <Transition name="export-feedback">
    <SettingsSection
      v-if="restore"
      title="恢复预览"
      description="核对备份内容与实际存档目录，确认后在重启时恢复。"
    >
      <article class="settings-card">
        <p class="settings-note">
          {{ date(restore!.created_at) }} · {{ restore!.game_count }} 部作品 ·
          {{ restore!.attachment_count }} 个附件 ·
          {{ size(restore!.size_bytes) }} 包 /
          {{ size(restore!.total_bytes) }} 展开 ·
          {{ restore!.mode === 'full_backup' ? '完整备份' : '游戏库导出' }}
        </p>
        <p v-if="!restore!.complete" class="settings-error" role="alert">
          此备份不完整，共 {{ restore!.missing_items.length }} 项缺失：
          {{ restore!.missing_items.join('、') }}
        </p>
        <SettingsChecklist
          v-model="restoreCategories"
          label="选择要恢复的类别"
          :options="restoreOptions"
          :disabled="busy"
        />
        <p v-if="fullLibraryRestore" class="settings-note">
          完整恢复会以备份替换所选内容，不叠加游玩时长。异机恢复会保留本机设备身份，
          恢复后自动同步暂停；云端缺少的记录不会被当作删除。
        </p>
        <div
          v-if="restoreCategories.includes('current_saves')"
          class="preference-fields"
        >
          <label
            v-for="(path, id) in restore!.save_paths"
            :key="id"
            class="preference-field"
            >实际存档恢复目录<PathInput
              v-model="destinations[id]"
              :placeholder="formatPath(path)"
            /><small
              >逐项确认目录。目标目录必须存在，不能选择整个游戏目录。</small
            ></label
          >
        </div>
        <div class="preference-actions">
          <button
            class="primary-button"
            :disabled="disabled || legacyPending || !restoreCategories.length"
            @click="confirmRestore"
          >
            确认重启时恢复</button
          ><button
            class="secondary-button"
            :disabled="busy"
            @click="restore = null"
          >
            关闭预览
          </button>
        </div>
      </article>
    </SettingsSection>
  </Transition>
  <SettingsSection
    title="自动导出"
    description="选择备份时机与保留数量，软件恢复运行后补跑错过的计划。"
  >
    <article class="settings-card">
      <SettingsSwitch
        v-model="config.automatic"
        label="启用自动导出"
        description="按选定的保存方式，自动珍藏游戏库。"
        :disabled="busy"
      />
      <Transition name="export-feedback">
        <div v-if="config.automatic">
          <div class="automatic-destination">
            <label class="preference-field"
              >保存到
              <select
                v-model="config.automatic_destination"
                :disabled="disabled"
                aria-label="自动导出保存到"
              >
                <option value="local">本地文件夹</option>
                <option value="sync_drive">同步盘</option>
                <option value="webdav">WebDAV</option>
              </select>
            </label>
            <Transition name="export-feedback" mode="out-in">
              <label
                v-if="config.automatic_destination === 'local'"
                key="local"
                class="preference-field"
                >自动备份目录
                <div class="preference-path">
                  <PathInput
                    v-model="config.automatic_directory"
                    :disabled="disabled"
                    placeholder="留空使用导出保存目录"
                  />
                  <button
                    class="secondary-button"
                    :disabled="disabled"
                    @click="chooseDirectory(true)"
                  >
                    选择文件夹
                  </button>
                </div>
              </label>
              <div
                v-else-if="config.automatic_destination === 'sync_drive'"
                key="sync_drive"
                class="automatic-destination-note"
              >
                <strong>同步盘备份目录</strong>
                <p>
                  {{
                    cloudSaveRoot
                      ? `${formatPath(cloudSaveRoot).replace(/[\\/]+$/, '')}/Backup`
                      : '请先在上方同步盘设置中选择根目录'
                  }}
                </p>
                <small>复用同步盘根目录，自动备份保存在 Backup 文件夹。</small>
              </div>
              <p v-else key="webdav" class="settings-note">
                使用下方 WebDAV 配置，自动上传；上传失败时保留本地副本。
              </p>
            </Transition>
          </div>
          <SettingsSwitch
            v-model="config.on_startup"
            label="每次打开软件"
            description="在异常会话修复与待恢复任务完成后备份。"
            :disabled="busy"
          />
          <SettingsSwitch
            v-model="config.on_game_exit"
            label="游戏退出并同步完成后"
            description="等待最终游玩记录与退出存档快照处理完成。"
            :disabled="busy"
          />
          <div class="preference-fields">
            <label class="preference-field"
              >自动备份模式<select v-model="config.mode" :disabled="disabled">
                <option value="full_backup">
                  完整备份（含字体、截图与存档）
                </option>
                <option value="library_export">游戏库导出</option>
              </select>
              <small
                >完整备份包含当前实际存档和软件管理的历史存档；两者都不包含程序或登录凭据。</small
              ></label
            >
            <label class="preference-field"
              >定时间隔（分钟）<input
                v-model.number="config.interval_minutes"
                type="number"
                min="0"
                max="10080"
              /><small>0 为关闭定时备份；应用保持运行时执行。</small></label
            ><label class="preference-field"
              >自动包最多保留<input
                v-model.number="config.retention"
                type="number"
                min="1"
                max="100"
              /><small
                >默认 10 份，范围 1～100；手动包和云端包不自动清理。</small
              ></label
            >
            <label class="preference-field"
              >单个备份包上限（GiB）<input
                v-model.number="config.max_archive_gib"
                type="number"
                min="3"
                max="256"
              /><small
                >默认 64 GiB，范围 3～256
                GiB；同时限制包文件和展开内容总量。</small
              ></label
            >
          </div>
        </div>
      </Transition>
      <div class="preference-actions">
        <button class="secondary-button" :disabled="disabled" @click="save">
          保存导出设置
        </button>
      </div>
    </article>
  </SettingsSection>
  <Transition name="export-feedback">
    <SettingsSection
      v-if="config.automatic_destination === 'webdav'"
      title="WebDAV 云备份"
      description="配置云端服务并上传或下载完整备份，恢复仍由你确认。"
    >
      <article class="settings-card">
        <div class="preference-fields">
          <label class="preference-field"
            >WebDAV 服务地址<input
              v-model="config.webdav_url"
              placeholder="https://example.com/dav/"
              autocomplete="off"
          /></label>
          <label class="preference-field"
            >云端相对目录<PathInput
              v-model="config.webdav_directory"
              placeholder="NekoBox/backups"
            /><small>不会自动删除云端备份。</small></label
          >
          <label class="preference-field"
            >用户名<input v-model="config.webdav_username" autocomplete="off"
          /></label>
          <label class="preference-field"
            >WebDAV 密码<input
              v-model="webdavPassword"
              type="password"
              autocomplete="new-password"
              :placeholder="
                hasWebdavPassword ? '已保存，留空保留' : '仅保存在系统凭据库'
              "
          /></label>
        </div>
        <div class="preference-actions">
          <button class="primary-button" :disabled="disabled" @click="save">
            保存备份与云端配置</button
          ><button
            class="secondary-button"
            :disabled="disabled || !config.webdav_url"
            @click="cloudTest"
          >
            测试已保存连接</button
          ><button
            class="secondary-button"
            :disabled="disabled || !config.webdav_url"
            @click="cloudList"
          >
            读取云端备份
          </button>
        </div>
        <p v-if="state?.cloud_status" class="settings-note" aria-live="polite">
          云端状态：{{ cloudLabels[state.cloud_status] ?? state.cloud_status
          }}{{ state.last_upload_at ? ` · ${date(state.last_upload_at)}` : '' }}
        </p>
        <div class="settings-backup-history">
          <div
            v-for="item in remote"
            :key="item.file_name"
            class="settings-backup-item"
          >
            <strong class="settings-backup-path">{{ item.file_name }}</strong
            ><button
              class="secondary-button"
              :disabled="disabled"
              @click="download(item.file_name)"
            >
              下载并预览
            </button>
          </div>
        </div>
      </article>
    </SettingsSection>
  </Transition>
</template>
<style scoped>
.export-controls {
  display: flex;
  align-items: end;
  gap: 16px;
  flex-wrap: wrap;
}
.export-controls > .preference-field {
  flex: 1 1 300px;
  min-width: 0;
}
.export-control-actions {
  margin: 0;
  flex: 0 0 auto;
}
.automatic-destination {
  display: grid;
  gap: 18px;
  padding-block: 18px;
}
.automatic-destination select {
  width: 100%;
  min-height: 44px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface);
  color: var(--text);
  padding: 10px 12px;
  font: inherit;
}
.automatic-destination select:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 3px;
}
.automatic-destination-note {
  padding: 16px;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--accent-wash);
}
.automatic-destination-note p {
  overflow-wrap: anywhere;
  margin: 8px 0;
}
.automatic-destination-note small {
  color: var(--muted);
  line-height: 1.7;
}
.export-workspace {
  overflow: hidden;
}
.export-hero {
  display: flex;
  align-items: center;
  gap: 18px;
  padding-bottom: 24px;
  animation: export-appear 360ms var(--ease-standard) both;
}
.export-emblem {
  display: grid;
  place-items: center;
  flex: 0 0 64px;
  height: 64px;
  border-radius: 20px;
  color: var(--accent-ink, var(--accent));
  background: var(--accent-wash);
}
.export-heading {
  flex: 1;
  min-width: 0;
}
.export-eyebrow {
  font-size: var(--type-small);
  color: var(--accent-ink, var(--accent));
}
.export-heading h4 {
  font-size: 20px;
  margin: 6px 0 8px;
}
.export-heading p {
  font-size: var(--type-small);
  color: var(--muted);
  line-height: 1.8;
}
.export-format {
  padding: 6px 10px;
  border: 1px solid var(--border);
  border-radius: 9px;
  color: var(--muted);
  font-size: var(--type-small);
}
.export-history-heading {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-top: 28px;
  padding-top: 24px;
  border-top: 1px solid var(--border);
}
.export-history-heading span,
.export-empty {
  color: var(--muted);
  font-size: var(--type-small);
}
.export-empty {
  padding: 24px 0 12px;
  line-height: 1.8;
}
.export-legacy {
  margin-top: 24px;
  border-top: 1px solid var(--border);
  padding-top: 16px;
}
.export-legacy summary {
  cursor: pointer;
  color: var(--muted);
  font-size: var(--type-small);
}
.export-feedback-enter-active,
.export-feedback-leave-active {
  transition:
    opacity 220ms var(--ease-standard),
    transform 220ms var(--ease-standard);
}
.export-feedback-enter-from,
.export-feedback-leave-to {
  opacity: 0;
  transform: translateY(8px);
}
.export-history-enter-active,
.export-history-leave-active,
.export-history-move {
  transition:
    opacity 260ms var(--ease-standard),
    transform 260ms var(--ease-standard);
}
.export-history-enter-from,
.export-history-leave-to {
  opacity: 0;
  transform: translateY(10px);
}
@keyframes export-appear {
  from {
    opacity: 0;
    transform: translateY(8px);
  }
  to {
    opacity: 1;
    transform: translateY(0);
  }
}
@media (max-width: 700px) {
  .export-hero {
    gap: 12px;
    flex-wrap: wrap;
  }
  .export-heading h4 {
    font-size: 18px;
  }
  .export-format {
    display: none;
  }
  .export-emblem {
    flex-basis: 48px;
    height: 48px;
    border-radius: 16px;
  }
}
:global(:root[data-motion='reduced']) .export-hero,
:global(:root[data-motion='reduced']) .export-feedback-enter-active,
:global(:root[data-motion='reduced']) .export-feedback-leave-active,
:global(:root[data-motion='reduced']) .export-history-enter-active,
:global(:root[data-motion='reduced']) .export-history-leave-active,
:global(:root[data-motion='reduced']) .export-history-move {
  animation: none;
  transition: none;
}
:global(:root[data-motion='light']) .export-hero {
  animation-duration: 180ms;
  animation-delay: 0ms;
}
@media (prefers-reduced-motion: reduce) {
  .export-hero,
  .export-feedback-enter-active,
  .export-feedback-leave-active,
  .export-history-enter-active,
  .export-history-leave-active,
  .export-history-move {
    animation: none;
    transition: none;
  }
}
</style>
