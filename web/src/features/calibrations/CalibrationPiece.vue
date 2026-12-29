<script setup lang="ts">
// A part of the camera's calibration set, on its own (P3.12): its title, what the set holds of
// it, and its runs, each beside the other. Not a fold: Settings' sections are found as one each.
defineProps<{
  /** Its title's ID, which names it. */
  id: string
  /** Its title. */
  title: string
}>()
</script>

<template>
  <section class="piece" :aria-labelledby="id">
    <h4 :id="id" class="piece-title">{{ title }}</h4>
    <div class="piece-state"><slot /></div>
    <div class="piece-runs"><slot name="runs" /></div>
  </section>
</template>

<style scoped>
.piece {
  display: grid;
  gap: var(--space-2);
  padding-block-start: var(--space-3);
  border-block-start: var(--hairline) solid var(--line-hairline);
}

.piece-title {
  font-size: var(--font-size-body);
  font-weight: var(--weight-semibold);
}

.piece-state {
  display: grid;
  gap: var(--space-2);
}

.piece-state :deep(p),
.piece-state :deep(ul) {
  max-inline-size: 40rem;
}

.piece-state :deep(ul) {
  display: grid;
  gap: var(--space-1);
  padding-inline-start: var(--space-6);
}

.piece-state :deep(.said) {
  color: var(--text-muted);
}

.piece-runs {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  align-items: stretch;
}
</style>
