<script setup lang="ts">
// The token's input (P2.22): a password's, so the token isn't shown as it is typed, with the five
// props and ADR-0007's look (`input.css`), its text as `v-model`. Nothing offers to complete it or
// to check its spelling, and nothing changes its case: a token is copied as it is.
import { CONTROL_DEFAULTS, useControl, type ControlProps } from '../../ui/control'

const props = withDefaults(defineProps<ControlProps>(), CONTROL_DEFAULTS)
const text = defineModel<string>({ required: true })
const control = useControl(props)
</script>

<template>
  <input
    :id="control.id.value"
    class="input"
    type="password"
    autocomplete="off"
    autocapitalize="off"
    spellcheck="false"
    :value="text"
    :aria-label="control.ariaLabel.value"
    :aria-describedby="control.describedBy.value"
    :aria-invalid="control.ariaInvalid.value"
    :disabled="disabled"
    :readonly="readonly"
    @input="text = ($event.target as HTMLInputElement).value"
  />
</template>

<style scoped src="../../ui/input.css"></style>
