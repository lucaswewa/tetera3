<script setup lang="ts">
// A question to answer before something is done (P1.27): P0.03's dialog, its question as its
// description, what it is about in its slot, and at its foot Cancel and the button that does it,
// last, as a dialog's primary is (ADR-0007): dangerous unless what it does can be undone.
// Cancel, Escape or a press beside it close it and do nothing.
import Button from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'

withDefaults(
  defineProps<{ title: string; question: string; confirm: string; danger?: boolean }>(),
  { danger: true },
)
const open = defineModel<boolean>('open', { required: true })
const emit = defineEmits<{ confirm: [] }>()

/** Told before the dialog closes, so what it was asked about is still known. */
function confirmed() {
  emit('confirm')
  open.value = false
}
</script>

<template>
  <Dialog v-model:open="open" :title="title" :description="question">
    <slot />
    <template #buttons>
      <Button label="Cancel" @click="open = false" />
      <Button :label="confirm" :kind="danger ? 'danger' : 'primary'" @click="confirmed" />
    </template>
  </Dialog>
</template>
