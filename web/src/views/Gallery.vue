<script setup lang="ts">
// The Gallery tab's view (P1.27): the feature's page, which fills the tab, with its title.
import { GalleryPage } from '../features/gallery'

defineOptions({ name: 'GalleryTab' })
</script>

<template>
  <GalleryPage />
</template>
