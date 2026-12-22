<script setup lang="ts">
// A dialog (ADR-0007): a task of its own over the dimmed page, on reka-ui's, open as `v-model:open`.
// Its title names it and its description says what it is for; its buttons are at its foot on the
// right, the primary last. The focus goes into it and stays; Escape or a press beside it closes
// it. The focus then goes back to what had it, by our own hand: reka-ui gives it back only to a
// trigger of its own, and a dialog opens from wherever the page likes.
import {
  DialogContent,
  DialogDescription,
  DialogOverlay,
  DialogPortal,
  DialogRoot,
  DialogTitle,
} from 'reka-ui'
import { useOpener } from './opener'

defineProps<{ title: string; description: string }>()
const open = defineModel<boolean>('open', { required: true })
const opener = useOpener(open)
</script>

<template>
  <DialogRoot v-model:open="open">
    <DialogPortal>
      <DialogOverlay class="ui-scrim" />
      <DialogContent class="ui-dialog" @close-auto-focus="opener.giveBack">
        <DialogTitle class="ui-dialog-title">{{ title }}</DialogTitle>
        <DialogDescription class="ui-dialog-about">{{ description }}</DialogDescription>
        <div class="ui-dialog-body"><slot /></div>
        <div class="ui-dialog-buttons"><slot name="buttons" /></div>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>
