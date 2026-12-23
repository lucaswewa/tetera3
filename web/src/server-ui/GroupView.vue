<script setup lang="ts">
// A `group` (ADR-0011): its elements, the slot, in a column or a row. Titled, it is a group its
// heading names, at `level`; folding, the one section of an Accordion, open or closed at first,
// that its title opens and closes. A fold without a title, which the server refuses, doesn't
// fold. After microscope's accordion and container elements, which `group` joins.
import { computed, ref, useId } from 'vue'
import Accordion from '../ui/Accordion.vue'
import AccordionSection from '../ui/AccordionSection.vue'
import type { GroupElement } from './types'

const props = defineProps<{ element: GroupElement; level: number }>()

const title = computed(() => props.element.title ?? '')
const folds = computed(
  () => title.value !== '' && (props.element.fold === 'open' || props.element.fold === 'closed'),
)
const open = ref(props.element.fold === 'open' ? ['group'] : [])
const layout = computed(() => (props.element.layout === 'row' ? 'row' : 'column'))
const headingId = useId()
const heading = computed(() => `h${Math.min(Math.max(Math.round(props.level), 1), 6)}`)
</script>

<template>
  <Accordion v-if="folds" v-model="open">
    <AccordionSection value="group" :title="title">
      <div class="elements" :class="layout"><slot /></div>
    </AccordionSection>
  </Accordion>
  <div v-else-if="title !== ''" class="group" role="group" :aria-labelledby="headingId">
    <component :is="heading" :id="headingId" class="title" :class="{ deep: level > 3 }">
      {{ title }}
    </component>
    <div class="elements" :class="layout"><slot /></div>
  </div>
  <div v-else class="elements" :class="layout"><slot /></div>
</template>

<style scoped>
.group {
  display: grid;
  gap: var(--space-2);
  min-width: 0;
}

.title {
  font-size: var(--font-size-title);
}

/* Below a section's title, a heading in the pane's text, as an Accordion's are. */
.title.deep {
  color: var(--text);
  font-size: var(--font-size-body);
  font-weight: var(--weight-semibold);
}

.elements {
  display: flex;
  min-width: 0;
}

.column {
  flex-direction: column;
  gap: var(--space-3);
}

.row {
  flex-flow: row wrap;
  align-items: flex-start;
  gap: var(--space-3) var(--space-4);
}

.row > :slotted(*) {
  flex: 1 1 12rem;
  min-width: 0;
}
</style>
