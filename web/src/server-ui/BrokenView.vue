<script setup lang="ts">
// An element bound to what its Thing lacks (ADR-0011): drawn with its label and why, and no
// control, so the rest of the panel works as usual. The server marks it `broken`; the app finds
// it too, from the descriptions. After microscope's notes of what isn't available.
import Icon from '../ui/Icon.vue'

defineProps<{ label: string; why: string }>()
</script>

<template>
  <div class="broken" data-broken="true">
    <span class="label">{{ label }}</span>
    <p class="why"><Icon class="mark" name="warning" />{{ why }}</p>
  </div>
</template>

<style scoped>
.broken {
  display: grid;
  gap: var(--space-1);
  min-width: 0;
}

.label {
  font-weight: var(--weight-semibold);
}

.why {
  display: flex;
  align-items: flex-start;
  gap: var(--space-1);
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.mark {
  color: var(--warning);
}
</style>
