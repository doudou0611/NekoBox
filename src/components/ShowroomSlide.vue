<script setup lang="ts">
import { RouterLink } from 'vue-router';
import PreviewIcon from './preview/PreviewIcon.vue';
import { STATUS_LABELS, type PreviewGame } from '../preview/data';
import { compactTime } from '../services/homeDashboard';

defineProps<{
  game: PreviewGame;
  artwork: {
    id: string;
    cover: string;
    scene: string;
    landscape: boolean;
    aspect: number;
    soft?: boolean;
    framed?: boolean;
  };
  index: number;
  count: number;
  running: boolean;
  launching: boolean;
  desktop: boolean;
}>();
defineEmits<{ start: [game: PreviewGame]; details: [game: PreviewGame] }>();
</script>

<template>
  <div class="showroom-slide" :data-presentation-game="game.game_id">
    <div class="showroom-artwork" aria-hidden="true">
      <Transition name="showroom-art">
        <div
          v-if="artwork.scene"
          :key="artwork.scene"
          class="showroom-art-layer"
          :data-artwork-game="artwork.id"
          :style="{ '--showroom-image-aspect': artwork.aspect }"
          :class="{
            'is-landscape': artwork.landscape,
            'is-soft': artwork.soft,
          }"
        >
          <img
            v-if="artwork.landscape"
            :src="artwork.scene"
            alt=""
            class="showroom-backdrop-image"
          />
          <img :src="artwork.scene" alt="" class="showroom-scene-image" />
          <div
            v-if="artwork.landscape"
            class="showroom-bottom-blur showroom-bottom-blur--soft"
          >
            <img class="showroom-blur-image" :src="artwork.scene" alt="" />
          </div>
          <div
            v-if="artwork.landscape"
            class="showroom-bottom-blur showroom-bottom-blur--deep"
          >
            <img class="showroom-blur-image" :src="artwork.scene" alt="" />
          </div>
          <div v-if="artwork.landscape" class="showroom-edge-blur">
            <img class="showroom-blur-image" :src="artwork.scene" alt="" />
          </div>
        </div>
      </Transition>
      <div class="showroom-wash"></div>
      <div class="showroom-bottom-fade"></div>
      <div class="showroom-edge-wash"></div>
      <div class="showroom-grain"></div>
    </div>
    <div class="showroom-edition" aria-hidden="true">
      <span>NEKOBOX / PRIVATE COLLECTION</span>
      <span
        >{{ String(Math.max(0, index + 1)).padStart(2, '0') }}<i></i
        >{{ String(count).padStart(2, '0') }}</span
      >
    </div>
    <div class="showroom-copy showroom-controls" :data-copy-game="game.game_id">
      <p class="showroom-kicker">
        <span></span
        >{{
          running
            ? '故事正在发生'
            : game.last_played_order
              ? '回到故事开始的地方'
              : '下一段故事，等你开启'
        }}<small v-if="!desktop">演示馆藏</small>
      </p>
      <p v-if="game.subtitle" class="showroom-subtitle">{{ game.subtitle }}</p>
      <h2 :title="game.title">{{ game.title }}</h2>
      <p class="showroom-meta">
        <span v-if="game.developer">{{ game.developer }}</span
        ><span v-if="game.year">{{ game.year }}</span
        ><span>{{ STATUS_LABELS[game.status] }}</span>
      </p>
      <div v-if="game.tags.length" class="showroom-tags">
        <span v-for="tag in game.tags.slice(0, 3)" :key="tag">{{ tag }}</span>
      </div>
      <div class="showroom-actions" :data-action-game="game.game_id">
        <button
          v-if="!running"
          type="button"
          class="primary-button"
          :disabled="launching"
          @click="$emit('start', game)"
        >
          <PreviewIcon name="play" :size="17" />{{
            launching
              ? '正在启动…'
              : game.last_played_order
                ? '继续游玩'
                : '开始游玩'
          }}
        </button>
        <RouterLink v-else :to="{ name: 'activity' }" class="primary-button"
          ><PreviewIcon name="clock" :size="17" />正在游玩</RouterLink
        >
        <button
          type="button"
          class="showroom-detail"
          @click="$emit('details', game)"
        >
          走近这个故事<PreviewIcon name="arrow" :size="17" />
        </button>
      </div>
      <p
        v-if="game.duration_minutes || game.playtime_seconds"
        class="showroom-playtime"
      >
        <PreviewIcon name="clock" :size="13" />已相伴
        {{ compactTime(game.playtime_seconds ?? game.duration_minutes * 60) }}
      </p>
    </div>
    <Transition name="showroom-frame">
      <div
        v-if="artwork.framed && artwork.cover"
        :key="artwork.cover"
        class="showroom-portrait"
      >
        <div class="showroom-portrait-mat">
          <div class="preview-cover">
            <img :src="artwork.cover" :alt="`${game.title} · 作品封面`" />
          </div>
          <span>A STORY WORTH KEEPING</span>
        </div>
        <span class="showroom-portrait-shadow"></span>
      </div>
    </Transition>
    <span class="showroom-scene-caption" aria-hidden="true"
      >STORIES STAY. MOMENTS RETURN.</span
    >
  </div>
</template>
