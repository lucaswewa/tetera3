// What makes a dialog modal (ADR-0007), in place of reka-ui's layers: the order in which dialogs,
// selects' lists and tooltips open, so that a dialog leaves a key or a press to what opened over
// it; and the page hidden from a screen reader while a dialog is open.
//
// reka-ui 2.12 read what was open over what through Vue's reactivity, with each open layer's
// element as a key, and Vue keeps such a key until the reading is read again, which never comes
// once its layer has closed: every closed dialog was kept, and every list, and every tooltip
// pressed while shown (P0.03's notes, after P1.30). The order here is a list replaced whole in a
// shallow ref, so that no element, and no layer, is ever a key.
import { computed, onScopeDispose, shallowRef, watch, type ComputedRef, type Ref } from 'vue'

/** One of what opens over the page, while it is open. */
interface Layer {
  /** It takes the pointer from what is under it, as a select's list and a dialog do. */
  readonly holds: boolean
}

/** What is open, in the order it opened. */
const opened = shallowRef<readonly Layer[]>([])

/** What has opened over a layer since it opened, and is open still. */
export interface Over {
  /** Something is: a key is that one's first. Read as the key comes. */
  readonly covered: () => boolean
  /** Something that takes the pointer is: a press beside the layer is that one's. */
  readonly held: ComputedRef<boolean>
}

/** A layer, open while `open` is, that `holds` the pointer or not; and what is over it. */
export function useLayer(open: Readonly<Ref<boolean>>, holds: boolean): Over {
  const layer: Layer = { holds }
  const leave = () => {
    if (opened.value.includes(layer)) opened.value = opened.value.filter((one) => one !== layer)
  }
  watch(
    open,
    (now) => {
      leave()
      if (now) opened.value = [...opened.value, layer]
    },
    { immediate: true, flush: 'sync' },
  )
  onScopeDispose(leave)
  const above = () => {
    const at = opened.value.indexOf(layer)
    return at < 0 ? [] : opened.value.slice(at + 1)
  }
  return {
    covered: () => above().length > 0,
    held: computed(() => above().some((one) => one.holds)),
  }
}

/** How many dialogs hide each element from a screen reader. */
const hiders = new WeakMap<Element, number>()
/** What was hidden before the first of them, to be left hidden. */
const hiddenAlready = new WeakSet<Element>()

/**
 * Hides from a screen reader all of the page but `kept`, the page's live regions and its scripts,
 * as reka-ui's dialog did: what holds one of them is gone into, and the rest is hidden whole.
 * What another dialog hides too stays hidden until both have shown it again, and what was hidden
 * already stays so. Returns what shows it again, once.
 */
export function hideOthers(kept: Element): () => void {
  const body = kept.ownerDocument.body
  if (!body.contains(kept)) return () => {}
  const stops = new Set<Element>([kept, ...body.querySelectorAll('[aria-live], script')])
  const holding = new Set<Element>()
  for (const stop of stops) {
    for (let at: Element | null = stop; at !== null && !holding.has(at); at = at.parentElement) {
      holding.add(at)
    }
  }
  const hidden: Element[] = []
  const hide = (parent: Element) => {
    for (const child of parent.children) {
      if (stops.has(child)) continue
      if (holding.has(child)) {
        hide(child)
        continue
      }
      const count = hiders.get(child) ?? 0
      if (count === 0) {
        const said = child.getAttribute('aria-hidden')
        if (said !== null && said !== 'false') hiddenAlready.add(child)
        else child.setAttribute('aria-hidden', 'true')
      }
      hiders.set(child, count + 1)
      hidden.push(child)
    }
  }
  hide(body)
  return () => {
    for (const child of hidden.splice(0)) {
      const count = (hiders.get(child) ?? 1) - 1
      if (count > 0) {
        hiders.set(child, count)
      } else {
        hiders.delete(child)
        if (!hiddenAlready.delete(child)) child.removeAttribute('aria-hidden')
      }
    }
  }
}
