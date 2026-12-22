<script setup lang="ts">
// A tab's view until its feature's phase replaces it (P1.11): the tab's name as its title, what
// the tab is to hold, and that it isn't there yet.
defineProps<{ title: string }>()
</script>

<template>
  <div class="tab-placeholder">
    <h1>{{ title }}</h1>
    <p><slot /></p>
    <p class="later">Not built yet.</p>
  </div>
</template>

<style scoped>
.tab-placeholder {
  display: grid;
  gap: var(--space-3);
  max-inline-size: 40rem;
  padding: var(--space-6);
}

.later {
  color: var(--text-muted);
}
</style>
