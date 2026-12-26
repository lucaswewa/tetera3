<script setup lang="ts">
// Signing out (P2.22, ADR-0033): a button of the sign-in's own icon, while the browser is signed
// in to a microscope that asks for its token, and never on loopback, where it asks for none. It
// asks first, in P0.03's dialog, as the token takes an administrator to find again; Sign out
// forgets it here, once the question has closed and given the focus back, and the sign-in's
// dialog asks for it again.
import { nextTick, shallowRef } from 'vue'
import Button from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'
import Tooltip from '../../ui/Tooltip.vue'
import { SIGN_OUT_ICON } from './icons'
import { SIGN_OUT_LABEL, SIGN_OUT_QUESTION, SIGN_OUT_TITLE, useSignIn } from './sign-in'

const signIn = useSignIn()
const asking = shallowRef(false)

async function signOut() {
  asking.value = false
  // The question gone first, so that the sign-in's dialog that follows takes the focus.
  await nextTick()
  signIn.signOut()
}
</script>

<template>
  <div class="sign-out">
    <Tooltip v-if="signIn.signedIn.value" :text="SIGN_OUT_LABEL">
      <button
        class="button alone bare"
        type="button"
        :aria-label="SIGN_OUT_LABEL"
        :aria-describedby="undefined"
        data-sign-out
        @click="asking = true"
      >
        <svg
          class="icon"
          :viewBox="SIGN_OUT_ICON.viewBox"
          fill="currentColor"
          focusable="false"
          aria-hidden="true"
        >
          <path v-for="(d, i) in SIGN_OUT_ICON.paths" :key="i" :d="d" />
        </svg>
      </button>
    </Tooltip>
    <Dialog v-model:open="asking" :title="SIGN_OUT_TITLE" :description="SIGN_OUT_QUESTION">
      <template #buttons>
        <Button label="Cancel" @click="asking = false" />
        <Button label="Sign out" kind="primary" @click="signOut" />
      </template>
    </Dialog>
  </div>
</template>

<style scoped src="../../ui/button.css"></style>
<style scoped>
.sign-out {
  display: contents;
}

.icon {
  flex: none;
  width: var(--icon);
  height: var(--icon);
}
</style>
