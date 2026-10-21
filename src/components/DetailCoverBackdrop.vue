<script setup lang="ts">
import type { DetailArtwork } from '../composables/useDetailArtwork';
defineProps<{ artwork?: DetailArtwork; portrait: string; settled: boolean }>();
</script>
<template>
  <div class="detail-cover-backdrop" aria-hidden="true">
    <Transition name="detail-cover-art">
      <div
        v-if="artwork"
        :key="artwork.source"
        class="detail-cover-art"
        :class="{ 'is-landscape': artwork.landscape }"
        :data-detail-artwork="artwork.game_id"
        :style="{ '--detail-art-aspect': artwork.aspect }"
      >
        <img :src="artwork.source" class="detail-cover-ambient" alt="" />
        <img
          v-if="artwork.landscape"
          :src="artwork.source"
          class="detail-cover-sharp"
          alt=""
        />
      </div>
    </Transition>
    <div class="detail-cover-shade" />
    <div class="detail-cover-edge" />
    <Transition name="detail-cover-frame">
      <div
        v-if="settled && portrait && !artwork?.landscape"
        class="detail-cover-keepsake"
      >
        <img :src="portrait" alt="" /><span>A STORY WORTH KEEPING</span>
      </div>
    </Transition>
  </div>
</template>
<style scoped>
.detail-cover-backdrop {
  position: absolute;
  inset: 0;
  overflow: hidden;
  pointer-events: none;
  z-index: -1;
  background:
    radial-gradient(
      ellipse at 80% 28%,
      var(--cover-mist, var(--halo)),
      transparent 78%
    ),
    var(--surface);
}
.detail-cover-art {
  position: absolute;
  inset: 0;
  container-type: size;
  animation: detail-cover-reveal 900ms cubic-bezier(0.22, 1, 0.36, 1) both;
  transform-origin: right center;
}
.detail-cover-ambient {
  position: absolute;
  inset: -32px;
  width: calc(100% + 64px);
  height: calc(100% + 64px);
  max-width: none;
  object-fit: cover;
  object-position: right center;
  filter: blur(28px) saturate(0.85);
  opacity: 0.6;
}
.detail-cover-sharp {
  position: absolute;
  top: 50%;
  right: 0;
  translate: 0 -50%;
  width: min(100cqw, calc(100cqh * var(--detail-art-aspect)));
  height: min(100cqh, calc(100cqw / var(--detail-art-aspect)));
  object-fit: contain;
  object-position: right center;
  mask-image:
    linear-gradient(90deg, transparent, #000 12%, #000 96%, transparent),
    linear-gradient(transparent, #000 4%, #000 90%, transparent);
  mask-composite: intersect;
}
.detail-cover-shade,
.detail-cover-edge {
  position: absolute;
  inset: 0;
}
.detail-cover-shade {
  background:
    linear-gradient(
      90deg,
      var(--surface),
      color-mix(in srgb, var(--surface) 92%, transparent) 23%,
      color-mix(in srgb, var(--surface) 34%, transparent) 62%,
      transparent
    ),
    linear-gradient(0deg, var(--surface), transparent 70%);
}
.detail-cover-edge {
  box-shadow: inset 0 0 65px 5px
    color-mix(in srgb, var(--surface) 75%, transparent);
}
.detail-cover-keepsake {
  position: absolute;
  width: clamp(156px, 22%, 264px);
  right: 8%;
  top: 15%;
  padding: 10px;
  background: var(--surface-glass);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-floating);
  transform: rotate(4deg);
}
.detail-cover-keepsake img {
  display: block;
  width: 100%;
  aspect-ratio: 3/4;
  object-fit: contain;
}
.detail-cover-keepsake span {
  display: block;
  margin-top: 9px;
  text-align: center;
  font-size: 7px;
  letter-spacing: 0.18em;
  color: var(--muted);
}
.detail-cover-art-enter-active,
.detail-cover-art-leave-active {
  transition: opacity 600ms ease;
}
.detail-cover-art-enter-from,
.detail-cover-art-leave-to {
  opacity: 0;
}
.detail-cover-frame-enter-active,
.detail-cover-frame-leave-active {
  transition:
    opacity 600ms ease,
    filter 600ms ease;
}
.detail-cover-frame-enter-from,
.detail-cover-frame-leave-to {
  opacity: 0;
  filter: blur(6px);
}
@media (max-width: 850px) {
  .detail-cover-keepsake {
    right: -6%;
    opacity: 0.4;
  }
}
@media (prefers-reduced-motion: reduce) {
  .detail-cover-backdrop * {
    transition: none !important;
  }
}
:root[data-motion='reduced'] .detail-cover-backdrop *,
:root[data-motion='light'] .detail-cover-backdrop * {
  transition: none !important;
}
</style>

<style scoped>
@keyframes detail-cover-reveal {
  from {
    opacity: 0;
    transform: scale(1.025);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
@media (prefers-reduced-motion: reduce) {
  .detail-cover-art {
    animation: none;
  }
}
:root[data-motion='reduced'] .detail-cover-art,
:root[data-motion='light'] .detail-cover-art {
  animation: none;
}
</style>
