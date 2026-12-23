<script setup lang="ts">
// A `text` (ADR-0011), on the panels' TextBox, with its length, one line or several, its help,
// and the service's reason when it refuses one. What is typed is written once typing stops
// (`DEBOUNCE`), and at once on Enter or on leaving it. While the reader is in it, it shows what
// they typed, whatever the service says meanwhile; once they leave, the service's value. After
// microscope's PropertyControl.vue, its text field.
import { ref, watch } from 'vue'
import Field from '../ui/Field.vue'
import BrokenView from './BrokenView.vue'
import TextBox from './TextBox.vue'
import { useBound } from './bound'
import { formatValue } from './format'
import type { TextElement } from './types'

const props = defineProps<{ element: TextElement; own: string }>()
const { value, broken, problem, writable, change, flush } = useBound(props.element, props.own, {
  readBackMs: props.element.read_back_ms,
  broken: props.element.broken,
})

const words = (now: unknown) =>
  typeof now === 'string' ? now : now === undefined || now === null ? '' : formatValue(now)
const inside = ref(false)
const draft = ref(words(value.value))
watch(value, (now) => {
  if (!inside.value) draft.value = words(now)
})

function typed(text: string): void {
  draft.value = text
  change(text)
}

/** The reader has left it: TextBox's `commit` has written what they typed, as they left. */
function left(): void {
  inside.value = false
  draft.value = words(value.value)
}
</script>

<template>
  <BrokenView v-if="broken !== undefined" :label="element.label" :why="broken" />
  <Field v-else :label="element.label" :hint="element.help ?? undefined" :error="problem">
    <div class="commits" @focusin="inside = true" @focusout="left">
      <TextBox
        :model-value="draft"
        :multiline="element.multiline === true"
        :max-length="element.max_length ?? undefined"
        :readonly="!writable"
        @update:model-value="typed"
        @commit="flush"
      />
    </div>
  </Field>
</template>

<style scoped>
.commits {
  min-width: 0;
}
</style>
