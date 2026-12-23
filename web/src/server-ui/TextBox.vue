<script setup lang="ts">
// Text typed, on one line or several (ADR-0007's look, `input.css`): the five props, its text as
// `v-model`, told as it is typed; `commit` says the reader is done with it, by Enter on one line,
// or by leaving it. Read-only, it is reached and read, and what is typed is let go. P0.03's set
// has no text field yet: this is the panels' own until it has.
import { CONTROL_DEFAULTS, useControl, type ControlProps } from '../ui/control'

const props = withDefaults(
  defineProps<ControlProps & { multiline?: boolean; maxLength?: number }>(),
  { ...CONTROL_DEFAULTS, multiline: false, maxLength: undefined },
)
const text = defineModel<string>({ required: true })
const emit = defineEmits<{ commit: [] }>()
const control = useControl(props)

function typed(event: Event): void {
  const input = event.target as HTMLInputElement | HTMLTextAreaElement
  if (props.readonly) input.value = text.value
  else text.value = input.value
}
</script>

<template>
  <textarea
    v-if="multiline"
    :id="control.id.value"
    class="input area"
    rows="3"
    :value="text"
    :maxlength="maxLength"
    :aria-label="control.ariaLabel.value"
    :aria-describedby="control.describedBy.value"
    :aria-invalid="control.ariaInvalid.value"
    :disabled="disabled"
    :readonly="readonly"
    @input="typed"
    @blur="emit('commit')"
  />
  <input
    v-else
    :id="control.id.value"
    class="input"
    type="text"
    autocomplete="off"
    :value="text"
    :maxlength="maxLength"
    :aria-label="control.ariaLabel.value"
    :aria-describedby="control.describedBy.value"
    :aria-invalid="control.ariaInvalid.value"
    :disabled="disabled"
    :readonly="readonly"
    @input="typed"
    @keydown.enter="emit('commit')"
    @blur="emit('commit')"
  />
</template>

<style scoped src="../ui/input.css"></style>
<style scoped>
.area {
  height: auto;
  padding-block: var(--space-1);
  resize: vertical;
}
</style>
