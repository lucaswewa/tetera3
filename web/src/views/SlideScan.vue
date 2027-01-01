<script setup lang="ts">
// The Slide Scan tab's view (P1.11): P4.07's slide scan, chosen among the service's scan
// workflows, set up, run, watched as its mosaic grows, and found in the Gallery, stitched.
import { SlideScanPage } from '../features/slide-scan'

defineOptions({ name: 'SlideScanTab' })
</script>

<template>
  <SlideScanPage />
</template>
