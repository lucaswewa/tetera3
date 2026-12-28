<script setup lang="ts">
// The Settings tab (P1.28), after microscope's `web/src/views/SettingsPage.vue`: its sections listed
// in a pane, this browser's preferences first, then the microscope's settings, and the one chosen
// beside them. The section is in the address, `#/settings/camera`; without one, or with one it
// doesn't know, it is Display. Simulation and Extensions (P2.17) are listed only while the service
// serves them. Under each section's heading, a line says whose its settings are: this browser's,
// or the microscope's. Camera–stage mapping and Calibration are M3's, each its phase's part
// (P3.12, P3.09).
import { computed, type Component } from 'vue'
import { RouterLink, useRoute } from 'vue-router'
import { useConnectionStore } from '../../api'
import { CalibrationSettings } from '../calibration-wizard'
import { MappingSettings } from '../calibrations'
import { ExtensionsSettings } from '../extensions'
import CameraSettings from './CameraSettings.vue'
import DisplaySettings from './DisplaySettings.vue'
import SimulationSettings from './SimulationSettings.vue'
import StageControlSettings from './StageControlSettings.vue'
import StageSettings from './StageSettings.vue'
import SystemSettings from './SystemSettings.vue'
import { groupOf, listed, sectionNamed, type SectionId } from './sections'

/** Each section's part of the tab. */
const PARTS: Readonly<Record<SectionId, Component>> = {
  display: DisplaySettings,
  'stage-control': StageControlSettings,
  stage: StageSettings,
  camera: CameraSettings,
  'camera-stage-mapping': MappingSettings,
  calibration: CalibrationSettings,
  simulation: SimulationSettings,
  extensions: ExtensionsSettings,
  system: SystemSettings,
}

const route = useRoute()
const connection = useConnectionStore()

const section = computed(() => sectionNamed(route.params.section))
const served = computed(() => {
  const all = connection.descriptions
  return all === undefined ? undefined : new Set(Object.keys(all))
})
const groups = computed(() => listed(served.value))
</script>

<template>
  <section class="settings-tab" aria-labelledby="settings-tab-title">
    <h1 id="settings-tab-title" class="visually-hidden">Settings</h1>
    <nav class="pane" aria-label="Settings’ sections">
      <div v-for="group in groups" :key="group.keeper" class="group">
        <h2 :id="`settings-group-${group.keeper}`" class="group-title">{{ group.title }}</h2>
        <ul class="links" :aria-labelledby="`settings-group-${group.keeper}`">
          <li v-for="item in group.sections" :key="item.id">
            <RouterLink
              class="link"
              :to="{ name: 'settings', params: { section: item.id } }"
              :aria-current="item.id === section.id ? 'page' : undefined"
              :data-section="item.id"
            >
              {{ item.title }}
            </RouterLink>
          </li>
        </ul>
      </div>
    </nav>
    <div class="scroller">
      <section
        :key="section.id"
        class="section"
        :data-section="section.id"
        aria-labelledby="settings-section-title"
      >
        <header class="head">
          <h2 id="settings-section-title" class="title">{{ section.title }}</h2>
          <p class="kept">{{ groupOf(section).said }}</p>
        </header>
        <component :is="PARTS[section.id]" />
      </section>
    </div>
  </section>
</template>

<style scoped>
.settings-tab {
  display: flex;
  block-size: 100%;
  overflow: hidden;
}

.pane {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: var(--space-6);
  inline-size: 15rem;
  max-inline-size: 35%;
  padding: var(--space-4);
  overflow-y: auto;
  border-inline-end: var(--hairline) solid var(--line-hairline);
  background: var(--surface-pane);
}

.group {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}

.group-title {
  color: var(--text-muted);
  font-size: var(--font-size-small);
  font-weight: var(--weight-semibold);
  letter-spacing: 0.04em;
  text-transform: uppercase;
}

.links {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
  padding: 0;
  list-style: none;
}

.link {
  display: block;
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-control);
  color: var(--text);
  text-decoration: none;
}

.link:hover {
  background: var(--surface-hover);
}

.link[aria-current='page'] {
  background: var(--accent-tint);
  color: var(--accent-text);
  font-weight: var(--weight-semibold);
}

.scroller {
  flex: 1;
  min-inline-size: 0;
  overflow-y: auto;
}

.section {
  display: flex;
  flex-direction: column;
  gap: var(--space-6);
  max-inline-size: 44rem;
  padding: var(--space-6);
}

.head {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}

.kept {
  color: var(--text-muted);
}
</style>
