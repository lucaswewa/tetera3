<script setup lang="ts">
// Rich text from a panel (ADR-0011): its spans drawn as elements, never as markup, so a panel
// can't put HTML or style in the page. Only an http or https URL with a host becomes a link,
// checked again here as the server did, and it opens outside the app, in a new tab, which it
// says. Ported from microscope's RichText.vue, with a new tab in place of its host's browser.
import { h, type VNodeChild } from 'vue'
import { isWebLink } from './format'
import type { RichText } from './types'

const props = defineProps<{ text: RichText }>()

function Spans(): VNodeChild[] {
  return props.text.map(({ text, bold, italic, href }) => {
    let node: VNodeChild = String(text ?? '')
    if (italic === true) node = h('em', node)
    if (bold === true) node = h('strong', node)
    if (typeof href === 'string' && isWebLink(href)) {
      const told = h('span', { class: 'visually-hidden' }, ' (opens in a new tab)')
      node = h('a', { href, target: '_blank', rel: 'noopener noreferrer' }, [node, told])
    }
    return node
  })
}
</script>

<template>
  <Spans />
</template>
