<script setup lang="ts">
// The Settings tab's view (P1.28): this browser's preferences and the microscope's settings, a
// section at a time, which the address names, `#/settings/<section>`.
import { SettingsPage } from '../features/settings'

defineOptions({ name: 'SettingsTab' })
</script>

<template>
  <SettingsPage />
</template>
