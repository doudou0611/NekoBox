<script setup lang="ts">
import { computed } from 'vue';
import { appSettings } from '../stores/settings';
import PosterDetail from './PreviewDetail.vue';
import CoverDetail from './CoverDetail.vue';
// The existing component is the complete default path. Only the selected page
// mounts; artwork requests and scoped cover styling cannot change poster mode.
const coverMode = computed(() => appSettings.value.detail_layout === 'cover');
</script>
<template>
  <CoverDetail v-if="coverMode" />
  <PosterDetail v-else />
</template>
