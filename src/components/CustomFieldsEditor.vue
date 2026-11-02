<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import HomeDialog from './home/HomeDialog.vue';
import PreviewIcon from './preview/PreviewIcon.vue';
import { errorText, notify } from '../stores/library';
import {
  CUSTOM_FIELD_TYPE_LABELS,
  emptyValueForType,
  type CustomFieldsService,
} from '../services/customFields';
import type {
  CustomFieldDefinition,
  CustomFieldDeleteImpact,
  CustomFieldOptionInput,
  CustomFieldType,
  CustomFieldValueData,
  CustomFieldsSnapshot,
} from '../types/customFields';

const props = withDefaults(
  defineProps<{
    gameId: string;
    service: CustomFieldsService;
    readonly?: boolean;
  }>(),
  { readonly: false },
);

const snapshot = ref<CustomFieldsSnapshot | null>(null);
const drafts = ref<Record<string, CustomFieldValueData>>({});
const loading = ref(false);
const error = ref('');
const managing = ref(false);
const busyFieldId = ref('');
const editorOpen = ref(false);
const editing = ref<CustomFieldDefinition | null>(null);
const formName = ref('');
const formType = ref<CustomFieldType>('text');
const formOptions = ref<{ localKey: string; id?: string; label: string }[]>([]);
const convertExisting = ref(false);
const savingDefinition = ref(false);
const definitionError = ref('');
const deleteOpen = ref(false);
const deleteImpact = ref<CustomFieldDeleteImpact | null>(null);
const deleting = ref(false);
const deleteError = ref('');
let revision = 0;

const definitions = computed(() => snapshot.value?.definitions ?? []);
const values = computed(() => snapshot.value?.values ?? []);
const typeOptions = (
  Object.entries(CUSTOM_FIELD_TYPE_LABELS) as [CustomFieldType, string][]
).map(([value, label]) => ({ value, label }));
const hasTypeChange = computed(
  () => editing.value !== null && editing.value.value_type !== formType.value,
);
const changeRequiresConfirmation = computed(() => {
  if (!editing.value) return false;
  if (hasTypeChange.value) return true;
  if (
    editing.value.value_type !== 'single_select' &&
    editing.value.value_type !== 'multi_select'
  ) {
    return false;
  }
  const existingIds = new Set(editing.value.options.map((option) => option.id));
  const nextIds = new Set(
    formOptions.value.flatMap((option) => (option.id ? [option.id] : [])),
  );
  return (
    existingIds.size !== nextIds.size ||
    [...existingIds].some((id) => !nextIds.has(id))
  );
});
const hasValueForEditingField = computed(
  () =>
    editing.value !== null &&
    values.value.some((value) => value.definition_id === editing.value?.id),
);

function localKey() {
  return crypto.randomUUID();
}

function resetDrafts(data: CustomFieldsSnapshot) {
  const next: Record<string, CustomFieldValueData> = {};
  for (const field of data.definitions) {
    const value = data.values.find(
      (candidate) => candidate.definition_id === field.id,
    );
    next[field.id] = value?.value ?? emptyValueForType(field.value_type);
  }
  drafts.value = next;
}

async function load() {
  const ticket = ++revision;
  loading.value = true;
  error.value = '';
  try {
    const data = await props.service.list(props.gameId);
    if (ticket !== revision) return;
    snapshot.value = data;
    resetDrafts(data);
  } catch (cause) {
    if (ticket === revision) error.value = errorText(cause);
  } finally {
    if (ticket === revision) loading.value = false;
  }
}

function valueRecord(definitionId: string) {
  return values.value.find((value) => value.definition_id === definitionId);
}

function hasExistingValue(definitionId: string) {
  return valueRecord(definitionId) !== undefined;
}

function currentDraft(definitionId: string): CustomFieldValueData {
  return drafts.value[definitionId] ?? '';
}

function stringDraft(definitionId: string) {
  const value = currentDraft(definitionId);
  return typeof value === 'string' ? value : '';
}

function numberDraft(definitionId: string) {
  const value = currentDraft(definitionId);
  return typeof value === 'number' ? String(value) : '';
}

function setStringDraft(definitionId: string, event: Event) {
  drafts.value = {
    ...drafts.value,
    [definitionId]: (event.target as HTMLInputElement).value,
  };
}

function setNumberDraft(definitionId: string, event: Event) {
  const raw = (event.target as HTMLInputElement).value;
  drafts.value = {
    ...drafts.value,
    [definitionId]: raw === '' ? 0 : Number(raw),
  };
}

function setBooleanDraft(definitionId: string, event: Event) {
  drafts.value = {
    ...drafts.value,
    [definitionId]: (event.target as HTMLSelectElement).value === 'true',
  };
}

function setSingleSelect(definitionId: string, event: Event) {
  setStringDraft(definitionId, event);
}

function isMultiSelected(definitionId: string, optionId: string) {
  const value = drafts.value[definitionId];
  return Array.isArray(value) && value.includes(optionId);
}

function toggleMulti(definitionId: string, optionId: string, checked: boolean) {
  const current = drafts.value[definitionId];
  const selected = new Set(Array.isArray(current) ? current : []);
  if (checked) selected.add(optionId);
  else selected.delete(optionId);
  drafts.value = {
    ...drafts.value,
    [definitionId]: [...selected],
  };
}

function canSaveValue(field: CustomFieldDefinition) {
  const draft = drafts.value[field.id];
  if (field.value_type === 'multi_select') return Array.isArray(draft);
  if (field.value_type === 'boolean') return typeof draft === 'boolean';
  if (field.value_type === 'number')
    return typeof draft === 'number' && Number.isFinite(draft);
  return typeof draft === 'string' && draft.trim().length > 0;
}

async function saveValue(field: CustomFieldDefinition) {
  if (!canSaveValue(field) || busyFieldId.value) return;
  busyFieldId.value = field.id;
  error.value = '';
  try {
    const value = await props.service.setValue(
      props.gameId,
      field.id,
      drafts.value[field.id]!,
    );
    const current = snapshot.value;
    if (current) {
      snapshot.value = {
        ...current,
        values: [
          ...current.values.filter((item) => item.definition_id !== field.id),
          value,
        ],
      };
    }
    notify(`已保存“${field.name}”。`);
  } catch (cause) {
    error.value = errorText(cause);
  } finally {
    busyFieldId.value = '';
  }
}

async function clearValue(field: CustomFieldDefinition) {
  if (busyFieldId.value) return;
  busyFieldId.value = field.id;
  error.value = '';
  try {
    await props.service.clearValue(props.gameId, field.id);
    const current = snapshot.value;
    if (current) {
      snapshot.value = {
        ...current,
        values: current.values.filter(
          (item) => item.definition_id !== field.id,
        ),
      };
    }
    drafts.value = {
      ...drafts.value,
      [field.id]: emptyValueForType(field.value_type),
    };
    notify(`已清空“${field.name}”。`);
  } catch (cause) {
    error.value = errorText(cause);
  } finally {
    busyFieldId.value = '';
  }
}

function addOption() {
  formOptions.value.push({
    localKey: localKey(),
    label: '',
  });
}

function moveOption(index: number, amount: number) {
  const target = index + amount;
  if (target < 0 || target >= formOptions.value.length) return;
  const next = [...formOptions.value];
  [next[index], next[target]] = [next[target]!, next[index]!];
  formOptions.value = next;
}

function openCreate() {
  editing.value = null;
  formName.value = '';
  formType.value = 'text';
  formOptions.value = [];
  convertExisting.value = false;
  definitionError.value = '';
  editorOpen.value = true;
}

function openEdit(field: CustomFieldDefinition) {
  editing.value = field;
  formName.value = field.name;
  formType.value = field.value_type;
  formOptions.value = field.options.map((option) => ({
    localKey: localKey(),
    id: option.id,
    label: option.label,
  }));
  convertExisting.value = false;
  definitionError.value = '';
  editorOpen.value = true;
}

function closeEditor() {
  if (savingDefinition.value) return;
  editorOpen.value = false;
}

function formOptionInputs(): CustomFieldOptionInput[] {
  if (formType.value !== 'single_select' && formType.value !== 'multi_select')
    return [];
  return formOptions.value.map((option) => ({
    ...(option.id ? { id: option.id } : {}),
    label: option.label.trim(),
  }));
}

function conversionFailuresText(reasons: string[]) {
  const unique = [...new Set(reasons)];
  return unique.join('；');
}

async function saveDefinition() {
  if (savingDefinition.value) return;
  const name = formName.value.trim();
  if (!name) {
    definitionError.value = '请填写字段名称。';
    return;
  }
  if (
    changeRequiresConfirmation.value &&
    hasValueForEditingField.value &&
    !convertExisting.value
  ) {
    definitionError.value =
      '此字段已有值。请确认转换，或先调整原值后再修改类型。';
    return;
  }
  savingDefinition.value = true;
  definitionError.value = '';
  try {
    if (editing.value) {
      const result = await props.service.update({
        definition_id: editing.value.id,
        name,
        value_type: formType.value,
        options: formOptionInputs(),
        convert_existing: convertExisting.value,
      });
      if (!result.applied) {
        definitionError.value = `有 ${result.unconvertible_values.length} 个作品的值无法转换：${conversionFailuresText(
          result.unconvertible_values.map((failure) => failure.reason),
        )}。字段和原值均未修改。`;
        return;
      }
      notify(`已更新字段“${name}”。`);
    } else {
      await props.service.create({
        name,
        value_type: formType.value,
        options: formOptionInputs(),
      });
      notify(`已添加字段“${name}”。`);
    }
    editorOpen.value = false;
    await load();
  } catch (cause) {
    definitionError.value = errorText(cause);
  } finally {
    savingDefinition.value = false;
  }
}

async function moveField(index: number, amount: number) {
  const target = index + amount;
  if (target < 0 || target >= definitions.value.length) return;
  const ids = definitions.value.map((field) => field.id);
  [ids[index], ids[target]] = [ids[target]!, ids[index]!];
  error.value = '';
  try {
    const definitions = await props.service.reorder(ids);
    if (snapshot.value) snapshot.value = { ...snapshot.value, definitions };
  } catch (cause) {
    error.value = errorText(cause);
  }
}

async function previewDelete(field: CustomFieldDefinition) {
  deleteImpact.value = null;
  deleteError.value = '';
  deleteOpen.value = true;
  try {
    deleteImpact.value = await props.service.previewDelete(field.id);
  } catch (cause) {
    deleteError.value = errorText(cause);
  }
}

function closeDelete() {
  if (deleting.value) return;
  deleteOpen.value = false;
}

async function confirmDelete() {
  const impact = deleteImpact.value;
  if (!impact || deleting.value) return;
  deleting.value = true;
  deleteError.value = '';
  try {
    await props.service.delete(impact.definition.id, impact.value_count);
    notify(`已删除字段“${impact.definition.name}”。`);
    deleteOpen.value = false;
    await load();
  } catch (cause) {
    deleteError.value = errorText(cause);
  } finally {
    deleting.value = false;
  }
}

watch(() => props.gameId, load, { immediate: true });
onBeforeUnmount(() => {
  revision++;
});
</script>

<template>
  <section
    class="workspace-card custom-fields-editor"
    aria-labelledby="custom-fields-title"
  >
    <header class="workspace-card-heading">
      <div>
        <h3 id="custom-fields-title">自定义字段</h3>
        <p>用适合自己的资料记录补充作品信息；字段名称变化不会丢失已有内容。</p>
      </div>
      <div v-if="!readonly" class="custom-fields-actions">
        <button
          type="button"
          class="quiet-button"
          :aria-pressed="managing"
          @click="managing = !managing"
        >
          {{ managing ? '完成管理' : '管理字段' }}
        </button>
        <button type="button" class="secondary-button" @click="openCreate">
          <PreviewIcon name="plus" :size="16" />新建字段
        </button>
      </div>
    </header>

    <p v-if="error" class="custom-fields-error" role="alert">
      {{ error }}
      <button type="button" class="quiet-button" @click="load">重试</button>
    </p>
    <div v-if="loading" class="custom-fields-empty" aria-busy="true">
      正在读取自定义字段…
    </div>
    <div v-else-if="!definitions.length" class="custom-fields-empty">
      <PreviewIcon name="spark" :size="24" />
      <div>
        <strong>还没有自定义字段</strong>
        <p>可记录评分依据、收藏版本、购入日期或任何适合自己的资料。</p>
      </div>
      <button
        v-if="!readonly"
        type="button"
        class="secondary-button"
        @click="openCreate"
      >
        添加第一个字段
      </button>
    </div>

    <div v-else class="custom-fields-list">
      <article
        v-for="(field, index) in definitions"
        :key="field.id"
        class="custom-field-row"
      >
        <header>
          <div>
            <h4>{{ field.name }}</h4>
            <span>{{ CUSTOM_FIELD_TYPE_LABELS[field.value_type] }}</span>
          </div>
          <div v-if="managing && !readonly" class="custom-field-admin">
            <button
              type="button"
              class="icon-button"
              :disabled="index === 0"
              :aria-label="`上移字段 ${field.name}`"
              @click="moveField(index, -1)"
            >
              ↑
            </button>
            <button
              type="button"
              class="icon-button"
              :disabled="index === definitions.length - 1"
              :aria-label="`下移字段 ${field.name}`"
              @click="moveField(index, 1)"
            >
              ↓
            </button>
            <button type="button" class="quiet-button" @click="openEdit(field)">
              编辑
            </button>
            <button
              type="button"
              class="quiet-button"
              @click="previewDelete(field)"
            >
              删除
            </button>
          </div>
        </header>

        <div class="custom-field-value">
          <input
            v-if="field.value_type === 'text'"
            :value="stringDraft(field.id)"
            :disabled="readonly || busyFieldId === field.id"
            maxlength="20000"
            :aria-label="field.name"
            placeholder="填写内容"
            @input="setStringDraft(field.id, $event)"
          />
          <input
            v-else-if="field.value_type === 'number'"
            :value="numberDraft(field.id)"
            type="number"
            step="any"
            :disabled="readonly || busyFieldId === field.id"
            :aria-label="field.name"
            placeholder="填写数值"
            @input="setNumberDraft(field.id, $event)"
          />
          <select
            v-else-if="field.value_type === 'boolean'"
            :value="String(currentDraft(field.id) === true)"
            :disabled="readonly || busyFieldId === field.id"
            :aria-label="field.name"
            @change="setBooleanDraft(field.id, $event)"
          >
            <option value="false">否</option>
            <option value="true">是</option>
          </select>
          <input
            v-else-if="field.value_type === 'date'"
            :value="stringDraft(field.id)"
            type="date"
            :disabled="readonly || busyFieldId === field.id"
            :aria-label="field.name"
            @input="setStringDraft(field.id, $event)"
          />
          <select
            v-else-if="field.value_type === 'single_select'"
            :value="stringDraft(field.id)"
            :disabled="readonly || busyFieldId === field.id"
            :aria-label="field.name"
            @change="setSingleSelect(field.id, $event)"
          >
            <option value="">请选择</option>
            <option
              v-for="option in field.options"
              :key="option.id"
              :value="option.id"
            >
              {{ option.label }}
            </option>
          </select>
          <fieldset
            v-else
            class="custom-field-multi"
            :disabled="readonly || busyFieldId === field.id"
          >
            <legend class="sr-only">{{ field.name }}</legend>
            <label v-for="option in field.options" :key="option.id">
              <input
                type="checkbox"
                :checked="isMultiSelected(field.id, option.id)"
                @change="
                  toggleMulti(
                    field.id,
                    option.id,
                    ($event.target as HTMLInputElement).checked,
                  )
                "
              />
              <span>{{ option.label }}</span>
            </label>
          </fieldset>
        </div>

        <footer v-if="!readonly">
          <button
            type="button"
            class="secondary-button"
            :disabled="busyFieldId === field.id || !canSaveValue(field)"
            @click="saveValue(field)"
          >
            {{ busyFieldId === field.id ? '保存中…' : '保存' }}
          </button>
          <button
            v-if="hasExistingValue(field.id)"
            type="button"
            class="quiet-button"
            :disabled="busyFieldId === field.id"
            @click="clearValue(field)"
          >
            清空此字段
          </button>
        </footer>
      </article>
    </div>
  </section>

  <HomeDialog
    :open="editorOpen"
    :title="editing ? '编辑自定义字段' : '新建自定义字段'"
    @close="closeEditor"
  >
    <form class="custom-field-form" @submit.prevent="saveDefinition">
      <label>
        <span>字段名称</span>
        <input
          v-model="formName"
          maxlength="80"
          autocomplete="off"
          placeholder="例如：购入日期"
          data-autofocus
        />
      </label>
      <label>
        <span>记录方式</span>
        <select v-model="formType">
          <option
            v-for="option in typeOptions"
            :key="option.value"
            :value="option.value"
          >
            {{ option.label }}
          </option>
        </select>
      </label>

      <div
        v-if="formType === 'single_select' || formType === 'multi_select'"
        class="custom-field-options"
      >
        <div>
          <strong>可选项</strong>
          <button type="button" class="quiet-button" @click="addOption">
            添加选项
          </button>
        </div>
        <p v-if="!formOptions.length">请至少添加一个选项。</p>
        <div
          v-for="(option, index) in formOptions"
          :key="option.localKey"
          class="custom-field-option-row"
        >
          <input
            v-model="option.label"
            maxlength="80"
            :aria-label="`选项 ${index + 1}`"
            placeholder="选项名称"
          />
          <button
            type="button"
            class="icon-button"
            :disabled="index === 0"
            :aria-label="`上移选项 ${index + 1}`"
            @click="moveOption(index, -1)"
          >
            ↑
          </button>
          <button
            type="button"
            class="icon-button"
            :disabled="index === formOptions.length - 1"
            :aria-label="`下移选项 ${index + 1}`"
            @click="moveOption(index, 1)"
          >
            ↓
          </button>
          <button
            type="button"
            class="icon-button"
            :aria-label="`删除选项 ${index + 1}`"
            @click="formOptions.splice(index, 1)"
          >
            <PreviewIcon name="close" :size="14" />
          </button>
        </div>
      </div>

      <label v-if="changeRequiresConfirmation" class="custom-field-convert">
        <input v-model="convertExisting" type="checkbox" />
        <span>
          转换已有值
          <small
            >仅在全部值都能转换时保存；无法转换时会列出原因并保持原数据。</small
          >
        </span>
      </label>

      <p v-if="definitionError" class="custom-fields-error" role="alert">
        {{ definitionError }}
      </p>
      <footer>
        <button type="button" class="quiet-button" @click="closeEditor">
          取消
        </button>
        <button
          type="submit"
          class="primary-button"
          :disabled="savingDefinition"
        >
          {{ savingDefinition ? '保存中…' : '保存字段' }}
        </button>
      </footer>
    </form>
  </HomeDialog>

  <HomeDialog :open="deleteOpen" title="删除自定义字段" @close="closeDelete">
    <div v-if="!deleteImpact && !deleteError" class="custom-fields-empty">
      正在检查此字段的影响范围…
    </div>
    <template v-else>
      <div v-if="deleteImpact" class="custom-field-delete-copy">
        <p>
          将删除字段
          <strong>“{{ deleteImpact.definition.name }}”</strong>，并移除
          <strong>{{ deleteImpact.value_count }}</strong> 个作品中的值。
        </p>
        <p>
          涉及 {{ deleteImpact.game_count }} 个作品。此操作不会删除作品本身。
        </p>
      </div>
      <p v-if="deleteError" class="custom-fields-error" role="alert">
        {{ deleteError }}
      </p>
      <footer>
        <button type="button" class="quiet-button" @click="closeDelete">
          取消
        </button>
        <button
          type="button"
          class="primary-button"
          :disabled="!deleteImpact || deleting"
          @click="confirmDelete"
        >
          {{ deleting ? '删除中…' : '确认删除' }}
        </button>
      </footer>
    </template>
  </HomeDialog>
</template>

<style scoped>
.custom-fields-editor {
  gap: 0;
}
.custom-fields-editor .workspace-card-heading {
  align-items: flex-start;
}
.custom-fields-editor .workspace-card-heading > div:first-child {
  flex: 1;
  min-width: 0;
}
.custom-fields-actions,
.custom-field-admin,
.custom-field-row footer,
.custom-field-form footer,
.custom-field-option-row,
.custom-field-delete-copy + footer {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.custom-fields-actions {
  justify-content: flex-end;
}
.custom-fields-list {
  display: grid;
  gap: 12px;
}
.custom-field-row {
  display: grid;
  gap: 12px;
  padding: 16px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  background: var(--surface-hover);
}
.custom-field-row > header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
}
.custom-field-row h4 {
  margin: 0;
  font-size: var(--type-body);
}
.custom-field-row header span {
  color: var(--muted);
  font-size: var(--type-small);
}
.custom-field-admin {
  justify-content: flex-end;
}
.custom-field-admin .icon-button {
  min-width: 28px;
  min-height: 28px;
}
.custom-field-admin .quiet-button {
  min-height: 28px;
  padding: 2px 6px;
}
.custom-field-value input,
.custom-field-value select,
.custom-field-form input,
.custom-field-form select {
  width: 100%;
  min-height: 42px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
  padding: 8px 12px;
  background: var(--surface);
  color: var(--text);
}
.custom-field-multi {
  display: flex;
  gap: 8px 16px;
  flex-wrap: wrap;
  margin: 0;
  padding: 0;
  border: 0;
}
.custom-field-multi label {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-height: 32px;
}
.custom-field-multi input {
  width: auto;
  min-height: 0;
  accent-color: var(--accent);
}
.custom-field-row footer .quiet-button {
  margin-left: auto;
}
.custom-fields-empty {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 16px;
  min-height: 120px;
  padding: 20px;
  border: 1px dashed var(--border);
  border-radius: var(--radius-control);
  color: var(--muted);
  text-align: left;
}
.custom-fields-empty > div {
  flex: 1;
}
.custom-fields-empty strong {
  color: var(--text);
}
.custom-fields-empty p {
  margin-top: 4px;
  font-size: var(--type-small);
}
.custom-fields-error {
  color: var(--danger, var(--text));
  font-size: var(--type-small);
}
.custom-field-form {
  display: grid;
  gap: 18px;
}
.custom-field-form > label,
.custom-field-form label > span,
.custom-field-options {
  display: grid;
  gap: 7px;
}
.custom-field-form label > span {
  font-size: var(--type-small);
  color: var(--muted);
}
.custom-field-options {
  padding: 14px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
}
.custom-field-options > div:first-child {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.custom-field-options > p {
  color: var(--muted);
  font-size: var(--type-small);
}
.custom-field-option-row {
  flex-wrap: nowrap;
}
.custom-field-option-row input {
  flex: 1;
}
.custom-field-option-row .icon-button {
  flex: 0 0 30px;
  width: 30px;
  height: 30px;
}
.custom-field-form .custom-field-convert {
  display: flex;
  grid-template-columns: none;
  align-items: flex-start;
  gap: 10px;
  padding: 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius-control);
}
.custom-field-convert input {
  width: auto;
  min-height: 0;
  margin-top: 3px;
  accent-color: var(--accent);
}
.custom-field-convert small {
  display: block;
  margin-top: 4px;
  color: var(--muted);
  font-size: var(--type-small);
}
.custom-field-form footer {
  justify-content: flex-end;
}
.custom-field-form footer .quiet-button {
  margin-left: auto;
}
.custom-field-delete-copy {
  display: grid;
  gap: 12px;
}
.custom-field-delete-copy p {
  color: var(--muted);
}
.custom-field-delete-copy strong {
  color: var(--text);
}
.custom-field-delete-copy + footer {
  justify-content: flex-end;
  margin-top: 24px;
}
@media (max-width: 680px) {
  .custom-fields-editor .workspace-card-heading,
  .custom-field-row > header {
    display: grid;
  }
  .custom-fields-actions,
  .custom-field-admin {
    justify-content: flex-start;
  }
  .custom-field-option-row {
    flex-wrap: wrap;
  }
}
</style>
