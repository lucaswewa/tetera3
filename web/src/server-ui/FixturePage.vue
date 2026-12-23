<script setup lang="ts">
// The panels' end-to-end tests' page (web/e2e/server-ui): a Thing's panel, in a pane as the app
// shows one. The Thing is the stub's `fixture`, whose panel has every element, unless the
// address names another, `?thing=<name>`, as for a manual check against the service. Nothing
// the app imports imports it.
import ThingPanel from './ThingPanel.vue'

const FIXTURE = 'fixture'
const thing = new URLSearchParams(location.search).get('thing') ?? FIXTURE
const title = thing === FIXTURE ? 'The fixture’s panel' : `${thing}’s panel`
</script>

<template>
  <main class="page">
    <h1>Server-described panels</h1>
    <section class="pane" aria-labelledby="fixture-title">
      <h2 id="fixture-title">{{ title }}</h2>
      <ThingPanel :thing="thing" />
    </section>
  </main>
</template>

<style scoped>
.page {
  display: grid;
  gap: var(--space-4);
  max-width: 44rem;
  padding: var(--space-6);
}

.pane {
  display: grid;
  gap: var(--space-4);
  padding: var(--space-4);
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-raised);
  background: var(--surface-pane);
}
</style>
