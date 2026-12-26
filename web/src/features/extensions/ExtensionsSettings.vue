<script setup lang="ts">
// Settings › Extensions (P2.17), after Tetera's `ExtensionsSection.vue`: what waits for the next
// start, and the service's restart, where power offers it; a package installed by its upload;
// the packages installed, each one's state, why, and what may be asked of it; and the live
// view's node. Every part reads the `extensions` and `preview` Things through the client's
// stores, and none of the packages' properties is observed: they are read every 5 s, and at
// once after a change. Listed in the tab's pane only while the service serves `extensions`.
import { useConnectionStore } from '../../api'
import LiveNodeChooser from './LiveNodeChooser.vue'
import PackageList from './PackageList.vue'
import PackageUpload from './PackageUpload.vue'
import RestartNotice from './RestartNotice.vue'
import { EXTENSIONS } from './extensions'

const connection = useConnectionStore()
</script>

<template>
  <div class="extensions">
    <p v-if="connection.descriptions === undefined" class="said" role="status">
      Reading what the microscope has…
    </p>
    <p v-else-if="connection.descriptions[EXTENSIONS] === undefined" class="said">
      This microscope takes no extensions.
    </p>
    <template v-else>
      <p class="about">
        An extension adds devices, nodes, workflows or panels to the microscope, from a package
        installed here. A package installed, changed or removed takes effect at the next start.
      </p>
      <RestartNotice />
      <PackageUpload />
      <PackageList />
      <LiveNodeChooser />
    </template>
  </div>
</template>

<style scoped>
.extensions {
  display: flex;
  flex-direction: column;
  gap: var(--space-6);
}

.about {
  max-inline-size: 40rem;
}

.said {
  color: var(--text-muted);
}
</style>
