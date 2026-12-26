<script setup lang="ts">
// The sign-in's dialog (P2.22, ADR-0033): shown while the microscope on the lab's network asks
// this browser for its token, and none is kept; P0.03's dialog, its description why it asks. Its
// field takes the token; Sign in, or Enter, gives it; the microscope checks it, and takes it, when
// the dialog closes and everything that waited goes on, or refuses it, which the field says, the
// focus back in it. One it can't check is said in a notice. While it is checked, the field is
// read-only and the button says so, and neither loses the focus. The dialog can't be sent away:
// without the token, nothing of the microscope works.
import { computed, nextTick, shallowRef, useId, useTemplateRef, watch } from 'vue'
import Button from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'
import Field from '../../ui/Field.vue'
import Notice from '../../ui/Notice.vue'
import {
  ASKED_SAID,
  REFUSED_SAID,
  SIGN_IN_TITLE,
  TOKEN_HINT,
  TOKEN_LABEL,
  UNCHECKED_TITLE,
  uncheckedSaid,
  useSignIn,
} from './sign-in'
import TokenInput from './TokenInput.vue'

const signIn = useSignIn()
const typed = shallowRef('')
const form = useId()
const body = useTemplateRef<HTMLElement>('body')

const description = computed(() => ASKED_SAID[signIn.asked.value ?? 'missing'])
const refused = computed(() =>
  signIn.outcome.value?.kind === 'refused' ? REFUSED_SAID : undefined,
)
const unchecked = computed(() => {
  const outcome = signIn.outcome.value
  return outcome?.kind === 'unchecked' ? uncheckedSaid(outcome.error) : undefined
})

async function submit() {
  const signed = await signIn.signIn(typed.value)
  if (signed === 'taken') {
    typed.value = ''
    return
  }
  // Refused or unchecked: the token's field again, its error read with it.
  await nextTick()
  const input = body.value?.querySelector('input')
  input?.focus()
  input?.select()
}

// What was typed for a dialog that closed isn't kept for the next.
watch(signIn.shown, (shown) => {
  if (!shown) typed.value = ''
})

/** The dialog stays: Escape and a press beside it don't close it. */
function stay() {
  // Nothing: it closes once the token is taken.
}
</script>

<template>
  <Dialog
    :open="signIn.shown.value"
    :title="SIGN_IN_TITLE"
    :description="description"
    @update:open="stay"
  >
    <form :id="form" ref="body" class="sign-in" novalidate @submit.prevent="submit">
      <Field :label="TOKEN_LABEL" :hint="TOKEN_HINT" :error="refused">
        <TokenInput v-model="typed" :readonly="signIn.checking.value" />
      </Field>
      <Notice v-if="unchecked !== undefined" tone="danger" :title="UNCHECKED_TITLE" live>
        {{ unchecked }}
      </Notice>
    </form>
    <template #buttons>
      <Button
        :label="signIn.checking.value ? 'Signing in…' : 'Sign in'"
        kind="primary"
        type="submit"
        :form="form"
      />
    </template>
  </Dialog>
</template>

<style scoped>
.sign-in {
  display: grid;
  gap: var(--space-3);
}
</style>
