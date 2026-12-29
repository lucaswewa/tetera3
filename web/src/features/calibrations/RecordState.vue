<script setup lang="ts">
// What a part says of its record while it has none to show (ADR-0039): that it is being read;
// that nothing was measured yet, in the part's own words; that what was kept is of a version
// this app doesn't read, or doesn't read, and is taken as not measured; that the read failed,
// with why and a way to try again; or that the microscope keeps no records to read.
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import type { Kept } from './records'

defineProps<{
  /** The record, as Settings has it. */
  kept: Kept<unknown>
  /** What the part says while nothing is measured: `It isn’t calibrated yet.` */
  none: string
}>()
const emit = defineEmits<{ again: [] }>()
</script>

<template>
  <p v-if="kept.state === 'reading'" class="said" role="status">Reading what was measured…</p>
  <p v-else-if="kept.state === 'none'" class="said">{{ none }}</p>
  <p v-else-if="kept.state === 'other-version'" class="said">
    What was measured was kept in version {{ kept.version }} of its record, which this app doesn’t
    read: it is taken as not measured. {{ none }}
  </p>
  <p v-else-if="kept.state === 'unreadable'" class="said">
    What was measured can’t be read: it is taken as not measured. {{ none }}
  </p>
  <p v-else-if="kept.state === 'unserved'" class="said">
    This microscope keeps no settings to read what was measured from.
  </p>
  <Notice v-else-if="kept.state === 'failed'" tone="danger" title="Couldn’t read what was measured">
    <p>{{ kept.why }}</p>
    <Button class="again" label="Try again" @click="emit('again')" />
  </Notice>
</template>

<style scoped>
.said {
  color: var(--text-muted);
  max-inline-size: 40rem;
}

.again {
  margin-block-start: var(--space-2);
}
</style>
