// The shortcuts' registry, ported from microscope's tests: the keys a press is, what runs and what
// is left alone, the keys taken refused, and a component's shortcuts gone with it.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, h, nextTick, ref, type App } from 'vue'
import {
  keyNames,
  keysOf,
  provideShortcuts,
  useShortcut,
  type Shortcut,
  type ShortcutRegistry,
} from './shortcuts'

/** A key pressed down at `target`, as the keyboard sends it. */
function press(key: string, init: KeyboardEventInit = {}, target: EventTarget = window) {
  const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init })
  target.dispatchEvent(event)
  return event
}

// Each app listens on the window until it is unmounted.
const apps: App[] = []
afterEach(() => {
  apps.splice(0).forEach((app) => app.unmount())
  document.body.innerHTML = ''
})

/** An app with a registry, a component registering `shortcuts` while `shown`, and what has the
 * keyboard while it is open: a dialog, a list and a menu, each with a button in it. */
function registry(...shortcuts: Shortcut[]) {
  const shown = ref(true)
  let made!: ShortcutRegistry
  const User = defineComponent(() => {
    useShortcut(...shortcuts)
    return () => h('input', { id: 'field' })
  })
  const Root = defineComponent(() => {
    made = provideShortcuts()
    return () => [
      shown.value ? h(User) : null,
      h('div', { contenteditable: 'true', id: 'editable' }),
      ...['dialog', 'alertdialog', 'listbox', 'menu'].map((role) =>
        h('div', { role }, [h('button', { id: `in-${role}` })]),
      ),
    ]
  })
  const element = document.createElement('div')
  document.body.append(element)
  const app = createApp(Root)
  app.mount(element)
  apps.push(app)
  return { shown, registry: made }
}

const shortcut = (keys: string, more: Partial<Shortcut> = {}): Shortcut => ({
  keys,
  description: `Do ${keys}`,
  group: 'Test',
  run: vi.fn(),
  ...more,
})

const byId = (id: string) => document.getElementById(id) as HTMLElement

describe('the keys of a key pressed', () => {
  it('are written as a shortcut writes them, a typed character taking Shift into itself', () => {
    const keys = (key: string, init: KeyboardEventInit = {}) =>
      keysOf(new KeyboardEvent('keydown', { key, ...init }))
    expect(keys('a')).toBe('a')
    expect(keys('ArrowDown', { shiftKey: true })).toBe('Shift+ArrowDown')
    expect(keys('s', { ctrlKey: true, altKey: true, shiftKey: true, metaKey: true })).toBe(
      'Ctrl+Alt+Meta+s',
    )
    expect(keys('PageUp', { ctrlKey: true, shiftKey: true })).toBe('Ctrl+Shift+PageUp')
    expect(keys('?', { shiftKey: true })).toBe('?')
    expect(keys('A', { shiftKey: true })).toBe('A')
    expect(keys(' ')).toBe(' ')
  })

  it('are shown each as itself, the arrows and symbols said by name', () => {
    expect(keyNames('Shift+ArrowDown')).toEqual([
      { shown: 'Shift', said: undefined },
      { shown: '↓', said: 'Down arrow' },
    ])
    expect(keyNames('?')).toEqual([{ shown: '?', said: 'Question mark' }])
    expect(keyNames('Ctrl++')).toEqual([
      { shown: 'Ctrl', said: undefined },
      { shown: '+', said: 'Plus' },
    ])
    expect(keyNames(' ')).toEqual([{ shown: 'Space', said: undefined }])
    expect(keyNames('PageDown')).toEqual([{ shown: 'Page Down', said: undefined }])
  })
})

describe('the registry', () => {
  it('runs the shortcut for the keys pressed, and claims the press', () => {
    const capture = shortcut('c')
    const next = shortcut('Shift+ArrowDown')
    registry(capture, next)
    const event = press('c')
    expect(capture.run).toHaveBeenCalledWith(event)
    expect(event.defaultPrevented).toBe(true)
    press('ArrowDown')
    press('ArrowDown', { shiftKey: true, ctrlKey: true })
    expect(next.run).not.toHaveBeenCalled()
    press('ArrowDown', { shiftKey: true })
    expect(next.run).toHaveBeenCalledOnce()
    expect(press('x').defaultPrevented).toBe(false)
  })

  it('leaves typing alone, unless a shortcut asks for it', () => {
    const capture = shortcut('c')
    const save = shortcut('Ctrl+s', { inFields: true })
    registry(capture, save)
    for (const id of ['field', 'editable']) {
      const event = press('c', {}, byId(id))
      expect(event.defaultPrevented, id).toBe(false)
    }
    expect(capture.run).not.toHaveBeenCalled()
    press('s', { ctrlKey: true }, byId('field'))
    expect(save.run).toHaveBeenCalledOnce()
  })

  it('leaves a press alone in a dialog, a list or a menu open, and one handled already', () => {
    const capture = shortcut('c', { inFields: true })
    registry(capture)
    for (const role of ['dialog', 'alertdialog', 'listbox', 'menu']) {
      expect(press('c', {}, byId(`in-${role}`)).defaultPrevented, role).toBe(false)
    }
    const handled = new KeyboardEvent('keydown', { key: 'c', bubbles: true, cancelable: true })
    handled.preventDefault()
    window.dispatchEvent(handled)
    const composing = press('c', { isComposing: true })
    expect(composing.defaultPrevented).toBe(false)
    expect(capture.run).not.toHaveBeenCalled()
  })

  it('refuses a second shortcut for keys taken, naming what has them', () => {
    const { registry: made } = registry(shortcut('c'))
    expect(() => made.add(shortcut('c', { description: 'Clear' }))).toThrow(
      'c is already the shortcut to “Do c”',
    )
    expect(made.shortcuts.value.map((s) => s.description)).toEqual(['Do c'])
  })

  it('keeps none of a component’s shortcuts when one of them is refused', () => {
    let made!: ShortcutRegistry
    const Late = defineComponent(() => {
      useShortcut(shortcut('x'), shortcut('c'), shortcut('y'))
      return () => null
    })
    const Root = defineComponent(() => {
      made = provideShortcuts()
      made.add(shortcut('c'))
      return () => h(Late)
    })
    const app = createApp(Root)
    let thrown: unknown
    app.config.errorHandler = (error) => (thrown = error)
    app.config.warnHandler = () => undefined
    app.mount(document.createElement('div'))
    apps.push(app)
    expect(String(thrown)).toContain('c is already the shortcut')
    expect(made.shortcuts.value.map((s) => s.keys)).toEqual(['c'])
  })

  it('lets a component’s shortcuts go with it, and their keys be taken again', async () => {
    const capture = shortcut('c')
    const { shown, registry: made } = registry(capture)
    shown.value = false
    await nextTick()
    press('c')
    expect(capture.run).not.toHaveBeenCalled()
    expect(made.shortcuts.value).toEqual([])
    shown.value = true
    await nextTick()
    press('c')
    expect(capture.run).toHaveBeenCalledOnce()
  })

  it('stops listening when the app that made it goes', () => {
    const capture = shortcut('c')
    registry(capture)
    apps.splice(0).forEach((app) => app.unmount())
    press('c')
    expect(capture.run).not.toHaveBeenCalled()
  })

  it('is refused to a component outside the shell', () => {
    const Alone = defineComponent(() => {
      useShortcut(shortcut('c'))
      return () => null
    })
    const app = createApp(Alone)
    let thrown: unknown
    app.config.errorHandler = (error) => (thrown = error)
    app.config.warnHandler = () => undefined
    app.mount(document.createElement('div'))
    apps.push(app)
    expect(String(thrown)).toContain('no shortcuts here: the shell provides them')
  })
})
