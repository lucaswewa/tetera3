<script setup lang="ts">
// A number, typed (ADR-0007), ported from Tetera's: the app's own, as reka-ui's moved a value
// into its range unsaid and read numbers by the computer's locale. It commits on Enter or when
// it loses focus; a value that isn't a number, has a comma, or is out of range is refused, and it
// says why, aloud too; Escape takes back what was typed; the arrows step it. A value of NaN is
// none yet. A count is `whole`. Its `unit` is shown after it and said with its value; `stepper`
// adds a button each way, out of the tab order, as the arrows already step it.
import { computed, ref, useId, watch } from 'vue'
import IconButton from './IconButton.vue'
import { CONTROL_DEFAULTS, useControl, type ControlProps } from './control'
import { formatNumber, readNumber, stepNumber, type Refusal } from './number'

const props = withDefaults(
  defineProps<
    ControlProps & {
      min?: number
      max?: number
      step?: number
      placeholder?: string
      whole?: boolean
      optional?: boolean
      unit?: string
      stepper?: boolean
    }
  >(),
  {
    ...CONTROL_DEFAULTS,
    min: undefined,
    max: undefined,
    step: 1,
    placeholder: undefined,
    whole: false,
    optional: false,
    unit: undefined,
    stepper: false,
  },
)
const value = defineModel<number>({ required: true })
const emit = defineEmits<{ refused: [refusal: Refusal] }>()

const shown = (now: number) => (Number.isNaN(now) ? '' : formatNumber(now))
const draft = ref(shown(value.value))
const refusal = ref<Refusal>()
const refusalId = useId()
const control = useControl(
  props,
  computed(() => (refusal.value === undefined ? undefined : refusalId)),
)
const range = computed(() => ({ min: props.min, max: props.max, whole: props.whole }))
const changeable = computed(() => !props.disabled && !props.readonly)

const said = computed(() => {
  const r = refusal.value
  if (r === undefined) return ''
  if (r.reason === 'below') return `At least ${formatNumber(r.min)}`
  if (r.reason === 'above') return `At most ${formatNumber(r.max)}`
  if (r.reason === 'not-whole') return 'A whole number'
  return r.reason === 'comma' ? 'Use a point, not a comma' : 'Not a number'
})

const valueText = computed(() =>
  props.unit === undefined || Number.isNaN(value.value)
    ? undefined
    : `${formatNumber(value.value)} ${props.unit}`,
)

// A value set from outside is shown, and whatever was refused is gone.
watch(value, (now) => {
  draft.value = shown(now)
  refusal.value = undefined
})

function commit(): void {
  if (!changeable.value) return
  if (draft.value.trim() === '' && (props.optional || Number.isNaN(value.value))) {
    refusal.value = undefined
    if (!Number.isNaN(value.value)) value.value = NaN
    return
  }
  const read = readNumber(draft.value, range.value)
  if (!read.ok) {
    refusal.value = read.refusal
    emit('refused', read.refusal)
    return
  }
  refusal.value = undefined
  if (read.value === value.value) draft.value = formatNumber(read.value)
  else value.value = read.value
}

function revert(): void {
  draft.value = shown(value.value)
  refusal.value = undefined
}

function stepBy(steps: number): void {
  if (!changeable.value) return
  const typed = readNumber(draft.value)
  const from = typed.ok ? typed.value : Number.isNaN(value.value) ? (props.min ?? 0) : value.value
  const next = stepNumber(from, steps, props.step, range.value)
  refusal.value = undefined
  if (next === value.value) draft.value = formatNumber(next)
  else value.value = next
}
</script>

<template>
  <span class="number">
    <span class="row">
      <IconButton
        v-if="stepper"
        icon="remove"
        label="Step down"
        tabindex="-1"
        :disabled="!changeable || (min !== undefined && value <= min)"
        @click="stepBy(-1)"
      />
      <input
        :id="control.id.value"
        v-model="draft"
        class="input"
        type="text"
        role="spinbutton"
        inputmode="decimal"
        autocomplete="off"
        :aria-valuenow="Number.isNaN(value) ? undefined : value"
        :aria-valuetext="valueText"
        :placeholder="placeholder"
        :aria-valuemin="min"
        :aria-valuemax="max"
        :aria-label="control.ariaLabel.value"
        :aria-describedby="control.describedBy.value"
        :aria-invalid="refusal !== undefined ? 'true' : control.ariaInvalid.value"
        :disabled="disabled"
        :readonly="readonly"
        @keydown.enter="commit"
        @keydown.esc="revert"
        @keydown.up.prevent="stepBy(1)"
        @keydown.down.prevent="stepBy(-1)"
        @blur="commit"
      />
      <span v-if="unit !== undefined" class="unit" aria-hidden="true">{{ unit }}</span>
      <IconButton
        v-if="stepper"
        icon="add"
        label="Step up"
        tabindex="-1"
        :disabled="!changeable || (max !== undefined && value >= max)"
        @click="stepBy(1)"
      />
    </span>
    <span :id="refusalId" class="refusal" aria-live="polite">{{ said }}</span>
  </span>
</template>

<style scoped src="./input.css"></style>

<style scoped>
.number {
  display: block;
  min-width: 0;
}

.row {
  display: flex;
  align-items: center;
  gap: var(--space-1);
}

.unit {
  flex: none;
  color: var(--text-muted);
}

/* Always there, as a live region is heard only once it exists; empty, it takes no room. */
.refusal {
  display: block;
  color: var(--danger);
  font-size: var(--font-size-small);
}

.refusal:not(:empty) {
  margin-top: var(--space-1);
}
</style>
