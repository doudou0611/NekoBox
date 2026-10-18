<script setup lang="ts">
import { formatPath } from '../services/pathDisplay';

const model = defineModel<string | null | undefined>();
function update(event: Event) {
  const value = (event.target as HTMLInputElement).value;
  // An unchanged display must not replace the original Windows path.
  if (value !== formatPath(model.value)) model.value = value;
}
</script>

<template>
  <input :value="formatPath(model)" @input="update" />
</template>
