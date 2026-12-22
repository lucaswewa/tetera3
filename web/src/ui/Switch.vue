<script setup lang="ts">
// A switch (ADR-0007), on reka-ui's: a button in the role of a switch, Space or Enter to turn
// it, on the five props, on or off as `v-model`. Read-only as the checkbox is. Its target is
// the least a control may be; the track and the knob in it, the tokens'.
import { SwitchRoot, SwitchThumb } from 'reka-ui'
import { CONTROL_DEFAULTS, useControl, type ControlProps } from './control'

const props = withDefaults(defineProps<ControlProps>(), CONTROL_DEFAULTS)
const on = defineModel<boolean>({ default: false })
const control = useControl(props)

function change(next: boolean) {
  if (!props.readonly) on.value = next
}
</script>

<template>
  <SwitchRoot
    :id="control.id.value"
    class="toggle"
    :model-value="on"
    :disabled="disabled"
    :aria-label="control.ariaLabel.value"
    :aria-describedby="control.describedBy.value"
    :aria-invalid="control.ariaInvalid.value"
    :aria-readonly="readonly ? 'true' : undefined"
    @update:model-value="change"
  >
    <span class="track"><SwitchThumb class="knob" /></span>
  </SwitchRoot>
</template>

<style scoped src="./switch.css"></style>
<style scoped>
.track {
  display: flex;
  align-items: center;
  width: var(--switch-width);
  height: var(--switch-height);
  padding: 0 calc((var(--switch-height) - var(--switch-knob)) / 2 - var(--hairline));
  border: var(--hairline) solid var(--line-field);
  border-radius: var(--radius-round);
  background: var(--surface-field);
}

.knob {
  width: var(--switch-knob);
  height: var(--switch-knob);
  border-radius: var(--radius-round);
  background: var(--text-muted);
  transition: transform var(--motion-short) var(--motion-curve);
}

[data-state='checked'] .track {
  border-color: var(--accent-fill);
  background: var(--accent-fill);
}

[data-state='checked'] .knob {
  background: var(--accent-on-fill);
  transform: translateX(calc(var(--switch-width) - var(--switch-height)));
}

.toggle:hover:not(:disabled, [aria-readonly='true'], [data-state='checked']) .track {
  border-color: var(--text);
}

/* Doubled by a ring outside it, so it shows on the accent's fill too. */
[aria-invalid='true'] .track {
  border-color: var(--danger);
  box-shadow: 0 0 0 var(--hairline) var(--danger);
}

[aria-readonly='true'] .track {
  border-color: var(--line-hairline);
  background: var(--surface-open);
}

[aria-readonly='true'] .knob {
  background: var(--text);
}

.toggle:disabled .track {
  border-color: var(--line-hairline);
  background: var(--surface-pane);
}

.toggle:disabled .knob {
  background: var(--text-muted);
}
</style>
