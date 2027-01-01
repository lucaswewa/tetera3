<script setup lang="ts">
// The Gallery tab's view (P1.27): the feature's page, which fills the tab, with its title. The
// dataset its viewer shows is the path's part after the tab's (P4.09), `#/gallery/<dataset>`, so
// that another tab can link to it, and Back closes it. Opened from a card, the viewer's path goes
// on the history; closed, the history goes back to the tab's own path if it came from there, or
// the path is put in its place.
import { computed } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { GalleryPage } from '../features/gallery'

defineOptions({ name: 'GalleryTab' })

const route = useRoute()
const router = useRouter()

/** The tab's own path, with no dataset viewed. */
const TAB = '/gallery'

const dataset = computed({
  get: () => {
    const section = route.params.section
    return typeof section === 'string' && section !== '' ? section : undefined
  },
  set: (id: string | undefined) => {
    if (id !== undefined) void router.push({ name: 'gallery', params: { section: id } })
    else if (router.options.history.state.back === TAB) router.back()
    else void router.replace({ name: 'gallery' })
  },
})
</script>

<template>
  <GalleryPage v-model:dataset="dataset" />
</template>
