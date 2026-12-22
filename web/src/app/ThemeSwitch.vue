<script setup lang="ts">
// The theme's switch (P1.11), at the rail's foot: the scheme in use turned over, light to dark or
// dark to light, kept by the look's store between visits (ADR-0007). Its icon and its name are
// what it switches to. The computer's own scheme is chosen again in Settings.
import { computed } from 'vue'
import { useLook } from '../theme/store'
import IconButton from '../ui/IconButton.vue'

const look = useLook()
const dark = computed(() => look.scheme === 'dark')

function turn() {
  look.theme = dark.value ? 'light' : 'dark'
}
</script>

<template>
  <IconButton
    class="theme-switch"
    :icon="dark ? 'theme-light' : 'theme-dark'"
    :label="dark ? 'Use the light theme' : 'Use the dark theme'"
    @click="turn"
  />
</template>
