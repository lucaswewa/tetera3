// What every control shares (ADR-0007): the same five props, with its value as `v-model`; and
// the field it may sit in, which labels and describes it. `Field` provides its context, and a
// control injects it, so neither names the other's ids.
import { computed, inject, useId, watchEffect, type InjectionKey, type Ref } from 'vue'

/** The five props every control takes. */
export interface ControlProps {
  /** Its element's id; one of its own if none. */
  id?: string
  /** Its name when no field labels it: its `aria-label`. */
  label?: string
  /** Not to be used, nor reached by keyboard. */
  disabled?: boolean
  /** Reached and read, not changed. */
  readonly?: boolean
  /** Its value is wrong, as its field's error says. */
  invalid?: boolean
}

/** The five props' defaults, for `withDefaults`. */
export const CONTROL_DEFAULTS = {
  id: undefined,
  label: undefined,
  disabled: false,
  readonly: false,
  invalid: false,
} as const

/** What a field tells the control in it. */
export interface FieldContext {
  /** The control's id, which the field's label is for: the control may set it. */
  readonly controlId: Ref<string>
  /** The label's own id, for a control `<label for>` can't name, as a group. */
  readonly labelId: string
  /** The ids of the field's hint and error, as the control's `aria-describedby`. */
  readonly describedBy: Readonly<Ref<string | undefined>>
  /** Whether the field holds an error. */
  readonly invalid: Readonly<Ref<boolean>>
}

export const FIELD: InjectionKey<FieldContext> = Symbol('the field')

/**
 * A control's wiring: its id, name, description and states, from its props and its field.
 * `own` is the id of what the control says of itself, as a number field's refusal.
 */
export function useControl(props: ControlProps, own?: Readonly<Ref<string | undefined>>) {
  const field = inject(FIELD, null)
  const fallback = useId()
  // A control given an id in a field tells the field, so the field's label stays its.
  watchEffect(() => {
    if (field !== null && props.id !== undefined) field.controlId.value = props.id
  })
  const id = computed(() => props.id ?? field?.controlId.value ?? fallback)
  const describedBy = computed(() => {
    const ids = [field?.describedBy.value, own?.value].filter((d) => d !== undefined && d !== '')
    return ids.length === 0 ? undefined : ids.join(' ')
  })
  const invalid = computed(() => props.invalid || (field?.invalid.value ?? false))
  return {
    id,
    /** Its `aria-label`: the label, unless a field's label names it. */
    ariaLabel: computed(() => (field === null ? props.label : undefined)),
    /** Its `aria-labelledby`, its field's label, for a control that isn't labelable. */
    labelledBy: field?.labelId,
    describedBy,
    invalid,
    /** Its `aria-invalid`: only when it is. */
    ariaInvalid: computed(() => (invalid.value ? 'true' : undefined)),
  }
}
