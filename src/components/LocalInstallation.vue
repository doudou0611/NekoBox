<script setup lang="ts">
import { formatPath } from '../services/pathDisplay';
import PathInput from './PathInput.vue';
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue';
import {
  local,
  api,
  desktop,
  errorText,
  notify,
  loadDetail,
  applyGameDetail,
  refreshLibrary,
  launchInstallation,
} from '../stores/library';
import InstallationSelect from './InstallationSelect.vue';
import PathRepairPanel from './PathRepairPanel.vue';
import GameRemovalDialog from './GameRemovalDialog.vue';
import { installationOptions } from '../services/installationVersions';
import SettingsChoice from './settings/SettingsChoice.vue';
import SettingsSwitch from './settings/SettingsSwitch.vue';
import GameProcessPicker from './GameProcessPicker.vue';
import PreviewIcon from './preview/PreviewIcon.vue';
import { launchEnvironment } from '../services/detailWorkspace';
import type { RunningProcess } from '../types/detailWorkspace';
import type {
  InstallationDetails,
  ImportPreviewCandidate,
} from '../types/local';
const isSteam = computed(() => detail.value?.source === 'steam');
// eslint-disable-next-line vue/prop-name-casing -- Existing detail component uses IPC naming.
const props = defineProps<{ game_id: string }>();
const game = computed(() => local.records[props.game_id]);
const selected = ref(''),
  detail = ref<InstallationDetails | null>(null);
const executable = ref(''),
  entryMode = ref(''),
  args = ref<string[]>([]),
  environment = ref<{ key: string; value: string }[]>([]),
  work = ref(''),
  mainProcess = ref('');
const trackHandoff = ref(true),
  idleTimeout = ref(0),
  steamAppId = ref(''),
  useLE = ref('inherit'),
  useMagpie = ref('inherit');
const toolOptions = [
  { value: 'inherit', label: '跟随全局' },
  { value: 'on', label: '启用' },
  { value: 'off', label: '关闭' },
];
const error = ref(''),
  busy = ref(false),
  loading = ref(false),
  processMessage = ref('');
const removing = ref(false);
const removeConfirm = ref(false);
const adding = ref(false);
const addDialog = ref<HTMLDialogElement>();
const addPreview = ref<ImportPreviewCandidate | null>(null);
const addExecutable = ref('');
const addError = ref('');
let disposed = false;
const selectedOption = computed(() =>
  installationOptions(game.value?.installations ?? []).find(
    (item) => item.value === selected.value,
  ),
);
const isLocal = computed(() => selectedOption.value?.source === '本地');
let version = 0;
watch(
  () => [props.game_id, game.value?.installations.map((i) => i.id).join(',')],
  () => {
    if (!game.value?.installations.some((i) => i.id === selected.value))
      selected.value =
        game.value?.installations.find(
          (i) => i.id === game.value?.preferred_installation_id,
        )?.id ??
        game.value?.installations[0]?.id ??
        '';
  },
  { immediate: true },
);
function assign(value: InstallationDetails) {
  detail.value = value;
  executable.value = value.executable_path ?? '';
  entryMode.value =
    executable.value &&
    !value.candidates.some((c) => c.path === executable.value)
      ? '__custom__'
      : executable.value;
  args.value = [...value.arguments];
  environment.value = Object.entries(value.environment).map(([key, value]) => ({
    key,
    value,
  }));
  work.value = value.working_directory ?? '';
  mainProcess.value = value.main_process_name ?? '';
  trackHandoff.value = value.track_after_launcher_exit;
  idleTimeout.value = value.idle_timeout_minutes ?? 0;
  steamAppId.value = value.steam_app_id ?? '';
  useLE.value =
    value.use_locale_emulator == null
      ? 'inherit'
      : value.use_locale_emulator
        ? 'on'
        : 'off';
  useMagpie.value =
    value.use_magpie == null ? 'inherit' : value.use_magpie ? 'on' : 'off';
}
watch(
  selected,
  async (id) => {
    const request = ++version;
    detail.value = null;
    if (!removing.value) removeConfirm.value = false;
    error.value = '';
    processMessage.value = '';
    loading.value = !!id;
    if (!id || !desktop) return;
    try {
      const value = await api('get_installation', { install_id: id });
      if (request === version) assign(value);
    } catch (e) {
      if (request === version) error.value = errorText(e);
    } finally {
      if (request === version) loading.value = false;
    }
  },
  { immediate: true },
);
onBeforeUnmount(() => {
  version++;
  disposed = true;
  addDialog.value?.close();
});
async function reloadRelocatedVersion() {
  const id = selected.value;
  try {
    await refreshLibrary();
    if (id !== selected.value || disposed) return;
    const value = await api('get_installation', { install_id: id });
    if (id === selected.value && !disposed) {
      assign(value);
      error.value = '';
    }
  } catch (cause) {
    if (id === selected.value && !disposed) error.value = errorText(cause);
  }
}
async function chooseVersion() {
  if (!desktop || adding.value || busy.value || removing.value) return;
  const gameId = props.game_id;
  adding.value = true;
  addError.value = '';
  try {
    const { open } = await import('@tauri-apps/plugin-dialog');
    const path = await open({
      directory: true,
      multiple: false,
      title: '选择要添加的游戏版本文件夹',
    });
    if (typeof path !== 'string' || disposed || props.game_id !== gameId)
      return;
    const preview = await api('preview_import', {
      roots: [path],
      follow_symlinks: false,
      single_directory: true,
    });
    if (disposed || props.game_id !== gameId) return;
    const item = preview.items[0];
    if (preview.items.length !== 1 || !item)
      throw new Error('所选文件夹没有可导入的游戏文件。');
    if (item.existing_game_id) {
      addError.value =
        item.existing_game_id === gameId
          ? '这个文件夹已是当前游戏的安装版本，无需重复添加。'
          : '这个文件夹已属于另一部作品，不能重复添加。';
      return;
    }
    addPreview.value = item;
    addExecutable.value =
      item.selected_executable ||
      (item.executables.length === 1 ? item.executables[0]!.path : '');
    if (item.executables.length > 1) {
      await nextTick();
      addDialog.value?.showModal();
    } else {
      await commitVersion(gameId);
    }
  } catch (cause) {
    if (!disposed && props.game_id === gameId)
      addError.value = errorText(cause);
  } finally {
    adding.value = false;
  }
}
async function commitVersion(gameId = props.game_id) {
  const item = addPreview.value;
  if (!item || disposed || gameId !== props.game_id) return;
  if (item.executables.length > 1 && !addExecutable.value) {
    addError.value = '请先选择这个版本的启动程序。';
    return;
  }
  adding.value = true;
  addError.value = '';
  try {
    const result = await api('import_prepared_game', {
      game_id: gameId,
      directory: item.directory,
      title: game.value?.title ?? item.folder_name,
      executable_path: addExecutable.value || null,
      preparation_id: null,
    });
    if (disposed || gameId !== props.game_id) return;
    applyGameDetail(result);
    selected.value =
      result.installations.find((i) => i.absolute_path === item.directory)
        ?.id ?? selected.value;
    addDialog.value?.close();
    addPreview.value = null;
    await refreshLibrary();
    await loadDetail(gameId);
    notify('游戏版本已添加，作品资料与游玩记录已保留。');
  } catch (cause) {
    if (!disposed && gameId === props.game_id)
      addError.value = errorText(cause);
  } finally {
    adding.value = false;
  }
}
async function save() {
  if (!detail.value || busy.value) return;
  const id = selected.value,
    gameId = props.game_id;
  busy.value = true;
  error.value = '';
  try {
    const env = launchEnvironment(environment.value);
    const result = await api('configure_installation', {
      install_id: id,
      executable_path: executable.value,
      arguments: [...args.value],
      working_directory: work.value.trim() || null,
      environment: env,
      steam_app_id: steamAppId.value.trim() || null,
      main_process_name: mainProcess.value.trim() || null,
      track_after_launcher_exit: trackHandoff.value,
      idle_timeout_minutes: idleTimeout.value || null,
      use_locale_emulator:
        useLE.value === 'inherit' ? null : useLE.value === 'on',
      use_magpie:
        useMagpie.value === 'inherit' ? null : useMagpie.value === 'on',
    });
    if (id !== selected.value || gameId !== props.game_id) return;
    assign(result);
    await loadDetail(gameId);
    notify('启动配置已保存，此版本已设为默认启动版本。');
  } catch (e) {
    if (id === selected.value) error.value = errorText(e);
  } finally {
    busy.value = false;
  }
}
async function choosePath(kind: 'executable' | 'work') {
  const id = selected.value;
  try {
    const { open } = await import('@tauri-apps/plugin-dialog');
    const file = await open(
      kind === 'work'
        ? {
            directory: true,
            multiple: false,
            defaultPath: work.value || detail.value?.absolute_path,
          }
        : {
            multiple: false,
            defaultPath: detail.value?.absolute_path,
            filters: [{ name: '游戏入口', extensions: ['exe', 'bat'] }],
          },
    );
    if (typeof file !== 'string' || id !== selected.value) return;
    if (kind === 'work') work.value = file;
    else {
      executable.value = file;
      entryMode.value = '__custom__';
    }
  } catch (e) {
    error.value = errorText(e);
  }
}
function chosenProcess(process: RunningProcess, applied: boolean) {
  mainProcess.value = process.name;
  trackHandoff.value = true;
  processMessage.value = applied
    ? `当前会话已切换到 ${process.name}（PID ${process.pid}）。保存配置可用于下次启动。`
    : `已选择 ${process.name}，保存配置后用于下次启动。`;
}
</script>
<template>
  <div class="detail-workspace launch-workspace">
    <header class="workspace-heading">
      <div>
        <p class="eyebrow">A DOOR TO THE STORY</p>
        <h2>启动</h2>
        <p>把入口准备好，让下一次相遇更轻松。</p>
      </div>
      <span class="workspace-status"
        ><PreviewIcon name="play" :size="15" />{{
          game?.installations.length || 0
        }}
        个安装版本</span
      >
    </header>
    <p v-if="!desktop" class="workspace-notice">
      离线原型没有真实安装实例，配置与进程选择仅在桌面版可用。
    </p>
    <section class="workspace-card" data-launch-section="installation">
      <header class="workspace-card-heading version-heading">
        <span class="workspace-number">01</span>
        <div>
          <h3>安装版本</h3>
          <p>每个版本保留独立的入口与启动偏好。</p>
        </div>
        <button
          type="button"
          class="secondary-button"
          :disabled="adding || busy || removing || !desktop"
          @click="chooseVersion"
        >
          <PreviewIcon name="plus" :size="16" />{{
            adding ? '正在添加…' : '添加游戏版本'
          }}
        </button>
      </header>
      <InstallationSelect
        v-model="selected"
        :installations="game?.installations ?? []"
        :disabled="busy || adding || removing || !desktop"
      />
      <div v-if="detail" class="installation-actions">
        <p class="workspace-hint">
          {{
            game?.preferred_installation_id === selected
              ? '默认启动版本'
              : '保存启动配置，可将此版本设为默认'
          }}
        </p>
        <button
          v-if="isLocal"
          class="text-button installation-remove"
          :disabled="busy || adding || removing"
          @click="removeConfirm = !removeConfirm"
        >
          <PreviewIcon name="trash" :size="15" />移除本地版本
        </button>
      </div>
      <GameRemovalDialog
        v-model="removeConfirm"
        :game-id="game_id"
        :install-id="selected"
        mode="version"
        @busy="removing = $event"
      />
      <p v-if="!game?.installations.length" class="workspace-hint">
        尚未导入游戏版本。游戏资料与游玩记录已保留，重新导入同一作品即可继续。
      </p>
      <p v-if="loading" role="status">正在读取此版本的配置…</p>
      <p
        v-if="addError && !addDialog?.open"
        class="workspace-error"
        role="alert"
      >
        {{ addError }}
      </p>
    </section>
    <PathRepairPanel
      v-if="desktop && selected"
      :key="selected"
      :install-id="selected"
      :source-path="
        game?.installations.find((i) => i.id === selected)?.absolute_path
      "
      @saved="reloadRelocatedVersion"
    />
    <fieldset
      v-if="game?.installations.length"
      class="workspace-editable"
      :disabled="busy || adding || removing || loading || !detail || !desktop"
    >
      <section
        v-if="isSteam"
        class="workspace-card"
        data-launch-section="entry"
      >
        <header class="workspace-card-heading">
          <span class="workspace-number">02</span>
          <div>
            <h3>通过 Steam 启动</h3>
            <p>AppID {{ steamAppId }} · 自动追踪安装目录中的游戏进程。</p>
          </div>
        </header>
      </section>
      <section v-else class="workspace-card" data-launch-section="entry">
        <header class="workspace-card-heading">
          <span class="workspace-number">02</span>
          <div>
            <h3>候选入口</h3>
            <p>选择实际运行游戏的文件。</p>
          </div>
        </header>
        <div class="workspace-path-row">
          <label class="workspace-field"
            ><span>候选入口</span
            ><select
              v-model="entryMode"
              @change="entryMode !== '__custom__' && (executable = entryMode)"
            >
              <option value="">请选择游戏入口</option>
              <option
                v-for="candidate in detail?.candidates"
                :key="candidate.path"
                :value="candidate.path"
              >
                {{
                  candidate.product_name || candidate.path.split(/[\\/]/).pop()
                }}
                · {{ formatPath(candidate.path) }}
              </option>
              <option value="__custom__">自定义入口</option>
            </select></label
          ><button
            class="secondary-button"
            type="button"
            @click="choosePath('executable')"
          >
            <PreviewIcon name="folder" :size="16" />浏览文件
          </button>
        </div>
        <label v-if="entryMode === '__custom__'" class="workspace-field"
          ><span>完整 EXE / BAT 路径</span
          ><PathInput v-model="executable" placeholder="游戏安装目录内的入口"
        /></label>
      </section>
      <section class="workspace-card" data-launch-section="arguments">
        <header class="workspace-card-heading">
          <span class="workspace-number">03</span>
          <div>
            <h3>启动参数</h3>
            <p>每行一个参数，路径包含空格也无需额外引号。</p>
          </div>
        </header>
        <div class="workspace-edit-rows">
          <div
            v-for="(_, index) in args"
            :key="index"
            class="workspace-argument-row"
          >
            <span>{{ String(index + 1).padStart(2, '0') }}</span
            ><input
              v-model="args[index]"
              :aria-label="`启动参数 ${index + 1}`"
              placeholder="例如 --windowed"
              maxlength="4096"
            /><button
              class="icon-button"
              type="button"
              :aria-label="`移除启动参数 ${index + 1}`"
              @click="args.splice(index, 1)"
            >
              <PreviewIcon name="close" :size="16" />
            </button>
          </div>
        </div>
        <p v-if="!args.length" class="workspace-empty">
          没有附加参数，按默认方式启动。
        </p>
        <button
          class="quiet-button workspace-add"
          type="button"
          :disabled="args.length >= 128"
          @click="args.push('')"
        >
          <PreviewIcon name="plus" :size="16" />添加参数
        </button>
      </section>
      <section class="workspace-card" data-launch-section="work">
        <header class="workspace-card-heading">
          <span class="workspace-number">04</span>
          <div>
            <h3>工作目录</h3>
            <p>留空时使用当前游戏安装目录。</p>
          </div>
        </header>
        <div class="workspace-path-row">
          <label class="workspace-field"
            ><span>工作目录</span
            ><PathInput
              v-model="work"
              :placeholder="
                formatPath(detail?.absolute_path) || '使用安装目录'
              " /></label
          ><button
            class="secondary-button"
            type="button"
            @click="choosePath('work')"
          >
            <PreviewIcon name="folder" :size="16" />选择目录
          </button>
        </div>
      </section>
      <section class="workspace-card" data-launch-section="environment">
        <header class="workspace-card-heading">
          <span class="workspace-number">05</span>
          <div>
            <h3>环境变量</h3>
            <p>为此游戏单独提供需要的环境值。</p>
          </div>
        </header>
        <div class="workspace-edit-rows">
          <div
            v-for="(row, index) in environment"
            :key="index"
            class="workspace-env-row"
          >
            <input
              v-model="row.key"
              :aria-label="`环境变量名称 ${index + 1}`"
              placeholder="变量名称"
              maxlength="128"
            /><span>=</span
            ><input
              v-model="row.value"
              :aria-label="`环境变量值 ${index + 1}`"
              placeholder="变量值"
              maxlength="4096"
            /><button
              class="icon-button"
              type="button"
              :aria-label="`移除环境变量 ${index + 1}`"
              @click="environment.splice(index, 1)"
            >
              <PreviewIcon name="close" :size="16" />
            </button>
          </div>
        </div>
        <p v-if="!environment.length" class="workspace-empty">
          没有单独配置环境变量。
        </p>
        <button
          class="quiet-button workspace-add"
          type="button"
          :disabled="environment.length >= 64"
          @click="environment.push({ key: '', value: '' })"
        >
          <PreviewIcon name="plus" :size="16" />添加环境变量
        </button>
      </section>
      <section class="workspace-card" data-launch-section="process">
        <header class="workspace-card-heading">
          <span class="workspace-number">06</span>
          <div>
            <h3>主进程选择</h3>
            <p>默认自动识别；游戏启动后，也可以手动选择真实进程。</p>
          </div>
        </header>
        <label class="workspace-field"
          ><span
            >主游戏进程名
            <small>{{ mainProcess ? '指定进程' : '自动识别' }}</small></span
          ><input
            v-model="mainProcess"
            maxlength="256"
            placeholder="自动识别，或填写 game.exe"
        /></label>
        <div class="workspace-process-actions">
          <GameProcessPicker
            :install-id="selected"
            :disabled="busy || removing || !detail"
            @selected="chosenProcess"
          /><button
            class="quiet-button"
            type="button"
            :disabled="!mainProcess"
            @click="
              mainProcess = '';
              processMessage = '保存后恢复自动识别。';
            "
          >
            恢复自动识别
          </button>
        </div>
        <p v-if="processMessage" class="workspace-hint" role="status">
          {{ processMessage }}
        </p>
        <details class="workspace-extra">
          <summary>计时与启动器跟踪</summary>
          <SettingsSwitch
            v-model="trackHandoff"
            :disabled="isSteam"
            :description="
              isSteam
                ? 'Steam 安装始终跟踪实际游戏进程。'
                : '自动跟踪本次启动后安装目录内的新游戏进程。'
            "
            label="启动器关闭后继续跟踪游戏"
          /><label class="workspace-field"
            ><span>空闲计时</span
            ><select v-model.number="idleTimeout">
              <option :value="0">持续计时（适合阅读）</option>
              <option :value="5">5 分钟无输入后暂停</option>
              <option :value="10">10 分钟无输入后暂停</option>
              <option :value="30">30 分钟无输入后暂停</option>
            </select></label
          >
          <p class="workspace-hint">
            系统睡眠和休眠不计时。恢复键鼠输入后继续累加。
          </p>
        </details>
      </section>
      <section class="workspace-card" data-launch-section="tools">
        <header class="workspace-card-heading">
          <span class="workspace-number">07</span>
          <div>
            <h3>外挂工具</h3>
            <p>跟随全局偏好，或为这个版本单独设定。</p>
          </div>
        </header>
        <div class="workspace-tool-grid">
          <SettingsChoice
            v-if="!isSteam"
            v-model="useLE"
            label="Locale Emulator"
            :options="toolOptions"
          /><SettingsChoice
            v-model="useMagpie"
            label="Magpie"
            :options="toolOptions"
          />
        </div>
        <p class="workspace-hint">
          工具路径在设置中统一配置。Magpie 缩放方案由 Magpie 管理。
        </p>
      </section>
    </fieldset>
    <div
      v-if="desktop"
      class="workspace-save-bar"
      role="region"
      aria-label="启动配置保存"
    >
      <div>
        <p v-if="error" class="workspace-error" role="alert">{{ error }}</p>
        <p v-else>
          {{ detail ? '保存配置并设为默认启动版本。' : '请先导入安装版本。' }}
        </p>
      </div>
      <button
        class="secondary-button"
        :disabled="
          busy || adding || removing || (!detail?.executable_path && !isSteam)
        "
        @click="detail && launchInstallation(detail.id)"
      >
        启动此版本</button
      ><button
        class="primary-button"
        :disabled="busy || adding || removing || !detail"
        @click="save"
      >
        <PreviewIcon name="check" :size="16" />{{
          busy ? '保存中…' : '保存启动配置'
        }}
      </button>
    </div>
    <dialog
      ref="addDialog"
      class="ui-dialog add-version-dialog"
      aria-labelledby="add-version-title"
      @cancel.prevent="!adding && addDialog?.close()"
    >
      <form @submit.prevent="!adding && commitVersion()">
        <h3 id="add-version-title">选择版本启动程序</h3>
        <p class="workspace-hint">{{ formatPath(addPreview?.directory) }}</p>
        <label class="preference-field"
          >启动程序<select v-model="addExecutable" :disabled="adding">
            <option value="">请选择启动程序</option>
            <option
              v-for="entry in addPreview?.executables ?? []"
              :key="entry.path"
              :value="entry.path"
            >
              {{ formatPath(entry.path) }}
            </option>
          </select></label
        >
        <p v-if="addError" class="workspace-error" role="alert">
          {{ addError }}
        </p>
        <footer class="dialog-actions">
          <button
            type="button"
            class="quiet-button"
            :disabled="adding"
            @click="addDialog?.close()"
          >
            取消
          </button>
          <button type="submit" class="primary-button" :disabled="adding">
            {{ adding ? '正在添加…' : '添加此版本' }}
          </button>
        </footer>
      </form>
    </dialog>
  </div>
</template>

<style>
.version-heading {
  flex-wrap: wrap;
}
.version-heading > div {
  flex: 1;
  min-width: 160px;
}
.version-heading > button {
  flex-shrink: 0;
}
.add-version-dialog {
  width: min(560px, calc(100vw - 32px));
  padding: 28px;
}
.add-version-dialog form {
  display: grid;
  gap: 20px;
}
.add-version-dialog .workspace-hint {
  overflow-wrap: anywhere;
}
.installation-actions {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-top: 12px;
  flex-wrap: wrap;
}
.installation-actions .workspace-hint {
  margin: 0;
}
.installation-remove {
  display: inline-flex;
  gap: 6px;
  align-items: center;
  color: var(--danger);
}
</style>
