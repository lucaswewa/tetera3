<script setup lang="ts">
// A dialog (ADR-0007): a task of its own over the dimmed page, open as `v-model:open`. Its title
// names it and its description says what it is for; its buttons are at its foot on the right, the
// primary last. The focus goes into it and stays, in reka-ui's focus scope; Escape or a press
// beside it closes it; the focus then goes back to what had it (`opener.ts`). Meanwhile the page
// is hidden from a screen reader, and neither scrolls nor takes the pointer, by reka-ui's lock.
//
// It is ours, on those parts of reka-ui, as reka-ui's own dialog kept every one it had closed
// (`modal.ts`). What that one did that a person or a screen reader meets, this one does as it
// did: the page hidden once the focus is in, and shown again before the focus goes back; a press
// for a context menu let be; a touch beside it closing it on its click, which would otherwise
// land on the page; a select's list or a tooltip open over it taking Escape first, and a list
// taking a press beside it.
import { FocusScope, useBodyScrollLock } from 'reka-ui'
import { nextTick, useId, useTemplateRef, watch } from 'vue'
import { hideOthers, useLayer } from './modal'
import { useOpener } from './opener'

defineProps<{ title: string; description: string }>()
const open = defineModel<boolean>('open', { required: true })
const opener = useOpener(open)
const { covered, held } = useLayer(open, true)
const ids = { title: useId(), about: useId() }
const content = useTemplateRef<HTMLElement>('content')
const locked = useBodyScrollLock(open.value)

/** What shows the page to a screen reader again, while it is hidden. */
let reveal: (() => void) | undefined
/** A touch beside it, until its click. */
let touch: AbortController | undefined

function escape(event: KeyboardEvent) {
  if (event.key === 'Escape' && !event.defaultPrevented && !covered()) open.value = false
}

watch(
  open,
  (now, _, onCleanup) => {
    locked.value = now
    if (!now) return
    window.addEventListener('keydown', escape)
    // As it closes, or goes while open: before its focus scope gives the focus back.
    onCleanup(() => {
      window.removeEventListener('keydown', escape)
      reveal?.()
      reveal = undefined
      touch?.abort()
    })
  },
  { immediate: true, flush: 'sync' },
)

// Two ticks on, once its focus scope has moved the focus in, as reka-ui's dialog waited.
watch(
  content,
  async (element, _, onCleanup) => {
    if (element === null) return
    let stale = false
    onCleanup(() => (stale = true))
    await nextTick()
    await nextTick()
    if (!stale && open.value) reveal = hideOthers(element)
  },
  { flush: 'sync' },
)

/** A press on the scrim: beside the dialog, or on it while a list open over it holds it. */
function pressed(event: PointerEvent) {
  touch?.abort()
  // As on reka-ui's, a press here takes no focus and starts no selection.
  if (event.button === 0) event.preventDefault()
  // One for a context menu is let be; one beside a list over the dialog is the list's.
  if (event.button === 2 || (event.button === 0 && event.ctrlKey) || held.value) return
  if (event.pointerType !== 'touch') {
    open.value = false
    return
  }
  touch = new AbortController()
  const close = () => {
    open.value = false
  }
  document.addEventListener('click', close, { once: true, signal: touch.signal })
}

function cancelled() {
  touch?.abort()
}
</script>

<template>
  <Teleport v-if="open" to="body">
    <div class="ui-scrim" @pointerdown="pressed" @pointercancel="cancelled" />
    <FocusScope as-child loop trapped @unmount-auto-focus="opener.giveBack">
      <div
        ref="content"
        class="ui-dialog"
        role="dialog"
        :aria-labelledby="ids.title"
        :aria-describedby="ids.about"
        :style="held ? { pointerEvents: 'none' } : undefined"
      >
        <h2 :id="ids.title" class="ui-dialog-title">{{ title }}</h2>
        <p :id="ids.about" class="ui-dialog-about">{{ description }}</p>
        <div class="ui-dialog-body"><slot /></div>
        <div class="ui-dialog-buttons"><slot name="buttons" /></div>
      </div>
    </FocusScope>
  </Teleport>
</template>
