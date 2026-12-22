<script setup lang="ts">
// A card (ADR-0007): a raised panel that groups what belongs together, as a capture in the
// Gallery or a block of settings; a title if given, the slot, and its actions at its foot.
defineProps<{ title?: string }>()
</script>

<template>
  <section class="card">
    <h3 v-if="title !== undefined" class="title">{{ title }}</h3>
    <slot />
    <div v-if="$slots.actions" class="actions"><slot name="actions" /></div>
  </section>
</template>

<style scoped>
.card {
  display: grid;
  gap: var(--space-2);
  padding: var(--space-4);
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-raised);
  background: var(--surface-raised);
  box-shadow: var(--shadow-card);
}

.title {
  font-size: var(--font-size-title);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--space-2);
}
</style>
