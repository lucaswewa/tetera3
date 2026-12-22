<script setup lang="ts">
// Sections that open and close (ADR-0007), ported from microscope's, on reka-ui's: any number
// open at once, their values as `v-model`. Each is an `AccordionSection`; ↑, ↓, Home and End
// move between their titles.
import { AccordionRoot } from 'reka-ui'

const open = defineModel<string[]>({ default: () => [] })
</script>

<template>
  <AccordionRoot v-model="open" type="multiple" class="accordion">
    <slot />
  </AccordionRoot>
</template>

<style scoped>
.accordion {
  border-block-start: var(--hairline) solid var(--line-hairline);
}
</style>
