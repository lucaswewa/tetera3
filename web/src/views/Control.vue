<script setup lang="ts">
// The Control tab's view: the stage's, the camera's and the light's controls beside the live
// image (P1.26).
import { ControlPage } from '../features/control'

defineOptions({ name: 'ControlTab' })
</script>

<template>
  <ControlPage />
</template>
