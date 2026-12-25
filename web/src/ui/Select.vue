<script setup lang="ts">
// One choice from a list that opens (ADR-0007), on reka-ui's: the five props, the chosen value
// as `v-model`. Its field shows the chosen option's label, written from its own options: reka-ui
// reads it from the list's items, which go as the list closes, and its placeholder showed for a
// moment after each choice (OScope's finding). Read-only, it is reached and doesn't open, so its
// keys and presses that would open it are stopped before reka-ui sees them. On happy-dom, reka-ui
// 2.12 opens on a key though `open` is held shut. In Chromium, its press keeps a click from
// focusing the field. Closed, reka-ui takes no key as a choice.
//
// That guard listens on the trigger itself, not through Vue. Vue marks an event with the time in
// the first of its handlers that sees it, and a later one on its path, attached in that same
// millisecond, lets the event go by. A Vue handler before reka-ui's took the key from it when the
// key came in the millisecond the select was drawn, as a test's does: the list then never opened.
//
// Its list doesn't make the page inert of its own, as reka-ui's would: reka-ui then reads what is
// open over what in a way that kept each closed list (`modal.ts`). Its lock makes the page inert
// still, and `layer.css` gives the list the pointer. Over a dialog, the list takes Escape first.
import {
  SelectContent,
  SelectItem,
  SelectItemIndicator,
  SelectItemText,
  SelectPortal,
  SelectRoot,
  SelectTrigger,
  SelectViewport,
} from 'reka-ui'
import { computed, onBeforeUnmount, onMounted, ref, useTemplateRef } from 'vue'
import Icon from './Icon.vue'
import { CONTROL_DEFAULTS, useControl, type ControlProps } from './control'
import { useLayer } from './modal'

/** An option: its value, and its label as shown. */
export interface Option {
  readonly value: string
  readonly label: string
  readonly disabled?: boolean
}

const props = withDefaults(
  defineProps<ControlProps & { options: readonly Option[]; placeholder?: string }>(),
  { ...CONTROL_DEFAULTS, placeholder: undefined },
)
const value = defineModel<string>({ default: '' })
const control = useControl(props)
const open = ref(false)
useLayer(open, true)

const chosen = computed(() => props.options.find((o) => o.value === value.value))

function opening(next: boolean) {
  open.value = next && !props.readonly
}

/** A read-only select's opening key or press, stopped; Tab still goes on. */
function guard(event: Event) {
  if (!props.readonly || (event instanceof KeyboardEvent && event.key === 'Tab')) return
  event.preventDefault()
  event.stopImmediatePropagation()
}

const trigger = useTemplateRef<{ $el: Element }>('trigger')
const GUARDED = ['keydown', 'pointerdown'] as const
onMounted(() => {
  for (const type of GUARDED) trigger.value?.$el.addEventListener(type, guard, { capture: true })
})
onBeforeUnmount(() => {
  for (const type of GUARDED) trigger.value?.$el.removeEventListener(type, guard, { capture: true })
})

function choose(next: unknown) {
  if (typeof next === 'string') value.value = next
}
</script>

<template>
  <SelectRoot
    :model-value="value"
    :open="open"
    :disabled="disabled"
    @update:open="opening"
    @update:model-value="choose"
  >
    <SelectTrigger
      :id="control.id.value"
      ref="trigger"
      class="input select"
      :aria-label="control.ariaLabel.value"
      :aria-describedby="control.describedBy.value"
      :aria-invalid="control.ariaInvalid.value"
      :aria-readonly="readonly ? 'true' : undefined"
    >
      <span class="chosen" :class="{ placeholder: chosen === undefined }">
        {{ chosen?.label ?? placeholder }}
      </span>
      <Icon name="chevron-down" />
    </SelectTrigger>
    <SelectPortal>
      <SelectContent
        class="ui-list"
        position="popper"
        :side-offset="4"
        :disable-outside-pointer-events="false"
      >
        <SelectViewport>
          <SelectItem
            v-for="option in options"
            :key="option.value"
            class="ui-option"
            :value="option.value"
            :disabled="option.disabled"
          >
            <span class="ui-mark">
              <SelectItemIndicator><Icon name="check" /></SelectItemIndicator>
            </span>
            <SelectItemText>{{ option.label }}</SelectItemText>
          </SelectItem>
        </SelectViewport>
      </SelectContent>
    </SelectPortal>
  </SelectRoot>
</template>

<style scoped src="./input.css"></style>
<style scoped>
.select {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  text-align: start;
  cursor: pointer;
}

.select[aria-readonly='true'] {
  cursor: default;
}

.chosen {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.placeholder {
  color: var(--text-muted);
}
</style>
