<script setup lang="ts">
// The connection's banner (P1.11), above the tab while the microscope doesn't answer: a warning
// while the app is trying again, a failure once the connection is lost, said as an alert; gone as
// soon as the microscope answers. One notice for both states, changed as the state changes, so a
// screen reader hears each change once.
import { computed } from 'vue'
import Notice from '../ui/Notice.vue'
import { useConnection } from './connection'

const state = useConnection()

const SAID = {
  reconnecting: {
    tone: 'warning',
    title: 'Reconnecting to the microscope…',
    text: 'What this tab shows may be out of date until it answers.',
  },
  lost: {
    tone: 'danger',
    title: 'Lost the connection to the microscope',
    text: 'The app will try again shortly. Until it answers, what this tab shows may be out of date.',
  },
} as const

const said = computed(() => (state.value === 'connected' ? undefined : SAID[state.value]))
</script>

<template>
  <div v-if="said !== undefined" class="connection-banner" :data-state="state">
    <Notice :tone="said.tone" :title="said.title" live>{{ said.text }}</Notice>
  </div>
</template>

<style scoped>
.connection-banner {
  padding: var(--space-2) var(--space-4) 0;
}
</style>
