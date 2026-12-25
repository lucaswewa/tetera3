<script setup lang="ts">
// A short text beside a control, shown under the pointer or the keyboard's focus (ADR-0007), on
// reka-ui's. reka-ui hides a tooltip whose control scrolls, and Tab scrolls a control into view,
// so a tooltip never showed for a control reached that way (OScope's finding): this one stays
// while the keyboard's focus is on its control, until Escape. Its control is the one element in
// its slot, described by the tooltip, as reka-ui gives it a hidden copy to point at; what is drawn
// is hidden from a screen reader, which would otherwise meet it again at the page's root. Over a
// dialog, it takes Escape first (`modal.ts`).
import {
  TooltipContent,
  TooltipPortal,
  TooltipProvider,
  TooltipRoot,
  TooltipTrigger,
} from 'reka-ui'
import { computed, ref } from 'vue'
import { useLayer } from './modal'

defineProps<{ text: string }>()

/** reka-ui's own reading: the pointer, or a focus it hasn't let go of. */
const pointed = ref(false)
/** The keyboard's focus on the control, and whether Escape has sent the tooltip away since. */
const focused = ref(false)
const dismissed = ref(false)
const open = computed(() => pointed.value || (focused.value && !dismissed.value))
useLayer(open, false)

function focus(event: FocusEvent) {
  focused.value = (event.target as Element).matches(':focus-visible')
  dismissed.value = false
}

function blur() {
  focused.value = false
}
</script>

<template>
  <TooltipProvider :delay-duration="500">
    <TooltipRoot :open="open" @update:open="pointed = $event">
      <TooltipTrigger as-child @focus="focus" @blur="blur">
        <slot />
      </TooltipTrigger>
      <TooltipPortal>
        <TooltipContent
          class="ui-tooltip"
          aria-hidden="true"
          side="top"
          :side-offset="4"
          @escape-key-down="dismissed = true"
        >
          {{ text }}
        </TooltipContent>
      </TooltipPortal>
    </TooltipRoot>
  </TooltipProvider>
</template>
