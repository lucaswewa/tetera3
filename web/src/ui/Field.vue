<script setup lang="ts">
// A control's field (ADR-0007): its label, a hint and an error, given to the control in it as
// its label and its description, so a screen reader reads them with the control.
import { computed, provide, ref, useId } from 'vue'
import { FIELD } from './control'

const props = withDefaults(defineProps<{ label: string; hint?: string; error?: string }>(), {
  hint: undefined,
  error: undefined,
})

const controlId = ref(useId())
const labelId = useId()
const hintId = useId()
const errorId = useId()
const has = (text: string | undefined) => text !== undefined && text !== ''

provide(FIELD, {
  controlId,
  labelId,
  describedBy: computed(() => {
    const ids = [has(props.hint) ? hintId : '', has(props.error) ? errorId : '']
    return ids.filter((id) => id !== '').join(' ') || undefined
  }),
  invalid: computed(() => has(props.error)),
})
</script>

<template>
  <div class="field">
    <label :id="labelId" class="label" :for="controlId">{{ label }}</label>
    <slot />
    <p v-if="has(hint)" :id="hintId" class="hint">{{ hint }}</p>
    <p v-if="has(error)" :id="errorId" class="error">{{ error }}</p>
  </div>
</template>

<style scoped>
.field {
  display: grid;
  align-content: start;
  gap: var(--space-1);
  min-width: 0;
}

.label {
  font-weight: var(--weight-semibold);
}

.hint {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.error {
  color: var(--danger);
  font-size: var(--font-size-small);
}
</style>
