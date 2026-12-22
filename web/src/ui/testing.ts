// Mounting a component in a unit test (ADR-0007), with Vue's own `createApp` on happy-dom, in
// place of @vue/test-utils, whose tree carried advisories. What it emits is recorded, and a
// `v-model` is kept, so a test reads it back as a page would.
import { vi } from 'vitest'
import { createApp, defineComponent, h, nextTick, reactive, type Component, type Slots } from 'vue'

/** A component mounted in the document. */
export interface Mounted {
  /** Its element's root, in the document. */
  readonly root: HTMLElement
  /** What it emitted, by event: each time, its arguments. */
  readonly emitted: Record<string, unknown[][]>
  /** Its props, which a test may change. */
  readonly props: Record<string, unknown>
  /** The first element matching `selector`, here or in a portal; throws if none. */
  find<E extends Element = HTMLElement>(selector: string): E
  unmount(): void
}

/** The events a test may read back. */
const EVENTS = [
  'update:modelValue',
  'update:open',
  'click',
  'press',
  'release',
  'refused',
  'dismiss',
]

/** `component` mounted with `props` and `slots`. `modelValue` (or `open`) is kept as a model. */
export function mount(
  component: Component,
  props: Record<string, unknown> = {},
  slots: Record<string, () => unknown> = {},
): Mounted {
  const state = reactive({ ...props })
  const emitted: Record<string, unknown[][]> = {}
  const root = document.createElement('div')
  document.body.append(root)
  const record =
    (name: string) =>
    (...args: unknown[]) => {
      ;(emitted[name] ??= []).push(args)
      const model = /^update:(.+)$/.exec(name)?.[1]
      if (model !== undefined) state[model] = args[0]
    }
  const on = Object.fromEntries(
    EVENTS.map((name) => [`on${name[0]?.toUpperCase()}${name.slice(1)}`, record(name)]),
  )
  const Host = defineComponent(() => () => h(component, { ...state, ...on }, slots as Slots))
  const app = createApp(Host)
  app.mount(root)
  return {
    root,
    emitted,
    props: state,
    find<E extends Element = HTMLElement>(selector: string): E {
      const found = root.querySelector<E>(selector) ?? document.body.querySelector<E>(selector)
      if (found === null) throw new Error(`nothing matches \`${selector}\``)
      return found
    },
    unmount() {
      app.unmount()
      root.remove()
    },
  }
}

/**
 * How long `until` keeps trying, in milliseconds: the bound of a failure, never what a test waits.
 * Under Vitest's own 5 s for a test, so that the failure said is the check's, not a timeout.
 */
const BOUND = 2_000

/**
 * `check` passed: tried at once, then every few milliseconds until it returns without throwing, and
 * what it returns is given back. Still throwing after the bound, its last failure is thrown, so the
 * test says what never came. For what should appear or change, however many turns it takes; to
 * hold that something stays as it was, act, then `settle`.
 */
export function until<T>(check: () => T): Promise<T> {
  return vi.waitFor(check, { timeout: BOUND, interval: 5 })
}

/**
 * Vue's and the DOM's work done, twice, for what a first update starts. Only to hold that
 * something stays absent or as it was: what should come is waited for with `until`.
 */
export async function settle(): Promise<void> {
  await nextTick()
  await new Promise((resolve) => setTimeout(resolve, 0))
  await nextTick()
}

/** A key pressed on `element`, down then up. */
export function press(element: Element, key: string): void {
  for (const type of ['keydown', 'keyup']) {
    element.dispatchEvent(new KeyboardEvent(type, { key, bubbles: true, cancelable: true }))
  }
}
