<script setup lang="ts">
// One section of an `Accordion` (ADR-0007), ported from microscope's: a title, a button in an
// <h3>, that opens and closes it, and the slot as its region, named by the title and drawn only
// while open; open, its title sits on the open surface.
import { AccordionContent, AccordionHeader, AccordionItem, AccordionTrigger } from 'reka-ui'
import Icon from './Icon.vue'

defineProps<{ value: string; title: string; disabled?: boolean }>()
</script>

<template>
  <AccordionItem :value="value" :disabled="disabled" class="section">
    <AccordionHeader class="header">
      <AccordionTrigger class="trigger">
        {{ title }}
        <Icon class="chevron" name="chevron-down" />
      </AccordionTrigger>
    </AccordionHeader>
    <AccordionContent class="content">
      <slot />
    </AccordionContent>
  </AccordionItem>
</template>

<style scoped>
.section {
  border-block-end: var(--hairline) solid var(--line-hairline);
}

/* An <h3>, in the pane's text, not a title's. */
.header {
  margin: 0;
  font: inherit;
}

.trigger {
  display: flex;
  align-items: center;
  justify-content: space-between;
  width: 100%;
  min-height: var(--control);
  padding: 0 var(--space-2);
  border: 0;
  background: none;
  color: var(--text);
  font: inherit;
  font-weight: var(--weight-semibold);
  text-align: start;
  cursor: pointer;
}

.trigger[data-state='open'] {
  background: var(--surface-open);
}

.trigger:hover:not(:disabled) {
  background: var(--surface-hover);
}

.trigger:disabled {
  color: var(--text-muted);
  cursor: not-allowed;
}

.trigger:focus-visible {
  outline-offset: calc(-1 * var(--focus-width));
}

.chevron {
  transition: transform var(--motion-long) var(--motion-curve);
}

.trigger[data-state='open'] .chevron {
  transform: rotate(180deg);
}

.content {
  padding: var(--space-2) var(--space-2) var(--space-3);
}
</style>
