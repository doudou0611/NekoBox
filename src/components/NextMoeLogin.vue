<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue';
import AccountCard from './account/AccountCard.vue';
import PreviewIcon from './preview/PreviewIcon.vue';
import { desktop } from '../stores/library';
import {
  nextmoeAccount as account,
  beginNextMoeLogin,
  cancelNextMoeLogin,
  refreshNextMoeAccount,
  logoutNextMoeAccount,
} from '../stores/nextmoeAccount';
onMounted(() => void refreshNextMoeAccount());
onUnmounted(() => void cancelNextMoeLogin());
</script>
<template>
  <AccountCard
    title="NextMoe"
    eyebrow="A NEW CONNECTION TO YOUR STORIES"
    logo="/brand/providers/nextmoe.webp"
    logo-alt="NextMoe 官方图标"
    :connected="account.account.status === 'authenticated'"
    :profile="
      account.account.profile
        ? {
            name:
              account.account.profile.nickname ||
              account.account.profile.username,
            detail: `NextMoe · ID ${account.account.profile.id}`,
            avatar: account.avatar_failed
              ? null
              : account.account.profile.avatar_url,
          }
        : undefined
    "
    @avatar-error="account.avatar_failed = true"
  >
    <p class="provider-copy">
      {{
        account.account.profile
          ? account.account.message
          : '连接你的 NextMoe 账户，让鲲 Galgame 的作品资料与你的游戏库相遇。'
      }}
    </p>
    <div
      class="nextmoe-consent"
      :class="{ waiting: !!account.flow_id }"
      :aria-busy="account.busy"
    >
      <span class="nextmoe-orbit" aria-hidden="true"
        ><PreviewIcon
          :name="account.account.status === 'authenticated' ? 'check' : 'spark'"
          :size="22"
      /></span>
      <div>
        <strong>{{
          account.flow_id
            ? '在浏览器中完成授权'
            : account.account.status === 'authenticated'
              ? '你的账户，已与故事相连'
              : '通过 NextMoe 安全连接'
        }}</strong>
        <p>
          {{
            account.flow_id
              ? '确认后，这里会自动更新。'
              : '使用个人授权读取作品资料，保留你的本地游戏库。'
          }}
        </p>
      </div>
    </div>
    <div class="provider-actions">
      <button
        v-if="account.account.status !== 'authenticated'"
        type="button"
        class="primary-button"
        :disabled="!desktop || account.busy"
        @click="beginNextMoeLogin"
      >
        <PreviewIcon name="arrow" :size="17" />{{
          account.busy ? '正在连接…' : '登录 NextMoe 账户'
        }}
      </button>
      <button
        v-if="account.flow_id || account.busy"
        type="button"
        class="quiet-button"
        @click="cancelNextMoeLogin"
      >
        取消登录
      </button>
      <template v-if="account.account.profile">
        <button
          type="button"
          class="secondary-button"
          :disabled="account.busy"
          @click="refreshNextMoeAccount"
        >
          <PreviewIcon name="refresh" :size="16" />刷新账户
        </button>
        <button
          type="button"
          class="quiet-button"
          :disabled="account.busy"
          @click="logoutNextMoeAccount"
        >
          退出登录
        </button>
      </template>
    </div>
    <Transition name="provider-feedback" mode="out-in">
      <p
        v-if="account.error"
        key="error"
        class="provider-feedback"
        role="alert"
      >
        {{ account.error }}
      </p>
      <p
        v-else-if="account.login_message"
        key="status"
        class="provider-feedback"
        role="status"
      >
        {{ account.login_message }}
      </p>
    </Transition>
    <small class="provider-security"
      ><PreviewIcon name="lock" :size="14" /><span
        >在系统浏览器中授权，登录凭证安全保存在本机系统凭据库。</span
      ></small
    >
    <p v-if="!desktop" class="provider-copy">
      请在桌面软件中连接你的 NextMoe 账户。
    </p>
  </AccountCard>
</template>
<style scoped>
.nextmoe-consent {
  position: relative;
  display: flex;
  align-items: center;
  gap: 16px;
  isolation: isolate;
  overflow: hidden;
  padding: 20px;
  margin-bottom: 24px;
  border: 1px solid color-mix(in srgb, var(--accent) 18%, var(--border));
  border-radius: 16px;
  background: linear-gradient(125deg, var(--accent-wash), var(--surface));
}
.nextmoe-consent::before {
  content: '';
  position: absolute;
  z-index: -1;
  width: 160px;
  height: 160px;
  right: -65px;
  top: -95px;
  border-radius: 50%;
  background: radial-gradient(
    circle,
    color-mix(in srgb, var(--accent) 14%, transparent),
    transparent 70%
  );
  transition: opacity 240ms ease;
}
.nextmoe-orbit {
  display: grid;
  place-items: center;
  flex: 0 0 44px;
  height: 44px;
  border-radius: 14px;
  color: var(--accent-ink, var(--accent));
  background: var(--surface);
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--accent) 16%, transparent);
}
.waiting .nextmoe-orbit {
  animation: nextmoe-breathe 2.4s ease-in-out infinite;
}
.nextmoe-consent strong {
  font-size: calc(13px * var(--font-scale, 1));
  color: var(--text);
}
.nextmoe-consent p {
  margin: 7px 0 0;
  font-size: calc(12px * var(--font-scale, 1));
  line-height: 1.8;
  color: var(--muted);
}
@keyframes nextmoe-breathe {
  50% {
    box-shadow: 0 0 0 6px var(--accent-wash);
    transform: translateY(-2px);
  }
}
:global(:root[data-motion='light'] .nextmoe-orbit),
:global(:root[data-motion='reduced'] .nextmoe-orbit) {
  animation: none;
}
:global(:root[data-motion='reduced'] .nextmoe-consent::before) {
  transition: none;
}
@media (prefers-reduced-motion: reduce) {
  .nextmoe-orbit {
    animation: none !important;
  }
  .nextmoe-consent::before {
    transition: none;
  }
}
@media (max-width: 480px) {
  .nextmoe-consent {
    padding: 16px;
    gap: 12px;
  }
}
</style>
