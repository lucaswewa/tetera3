<script setup lang="ts">
// A paragraph of help, with bullets after it (ADR-0011's `help`), in rich text. After
// microscope's text and bullets elements, which `help` joins.
import RichText from './RichText.vue'
import type { HelpElement } from './types'

defineProps<{ element: HelpElement }>()
</script>

<template>
  <div class="help">
    <p><RichText :text="element.text" /></p>
    <ul v-if="element.bullets !== undefined && element.bullets.length > 0">
      <li v-for="(bullet, n) in element.bullets" :key="n"><RichText :text="bullet" /></li>
    </ul>
  </div>
</template>

<style scoped>
.help {
  display: grid;
  gap: var(--space-1);
  max-width: 40rem;
}

ul {
  padding-inline-start: var(--space-6);
}
</style>
