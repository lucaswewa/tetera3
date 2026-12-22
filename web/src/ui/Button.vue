<script setup lang="ts">
// A button (ADR-0007): one of four kinds, primary one to a task; its label is its text, and an
// icon may stand before it, saying nothing more. Of the five props, a button takes three: it is
// neither read-only nor invalid. It is a button, not a form's submit, unless asked.
import Icon from './Icon.vue'
import type { IconName } from './icons'

/** A button's kind: primary, one to a task; outlined; dangerous, to delete or shut down; bare. */
export type ButtonKind = 'primary' | 'outlined' | 'danger' | 'bare'

withDefaults(
  defineProps<{
    label: string
    id?: string
    disabled?: boolean
    kind?: ButtonKind
    icon?: IconName
    type?: 'button' | 'submit'
  }>(),
  { id: undefined, disabled: false, kind: 'outlined', icon: undefined, type: 'button' },
)
const emit = defineEmits<{ click: [event: MouseEvent] }>()
</script>

<template>
  <button
    :id="id"
    class="button"
    :class="kind"
    :type="type"
    :disabled="disabled"
    @click="emit('click', $event)"
  >
    <Icon v-if="icon !== undefined" :name="icon" />
    {{ label }}
  </button>
</template>

<style scoped src="./button.css"></style>
