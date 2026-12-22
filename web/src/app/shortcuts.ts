// The keyboard's shortcuts (P1.11), ported from microscope's: a registry the shell makes, which
// the shell and every tab add to with `useShortcut` for as long as they are shown, and which the
// `?` dialog lists. A key pressed runs the shortcut registered for it, unless something else has
// it: what handled it already, a field being typed in, or a dialog, a list or a menu open.
import {
  inject,
  onScopeDispose,
  provide,
  shallowRef,
  type InjectionKey,
  type ShallowRef,
} from 'vue'

/** A shortcut, as a component registers it. */
export interface Shortcut {
  /**
   * Its keys: `KeyboardEvent.key`, after any of `Ctrl+`, `Alt+`, `Shift+` and `Meta+`, in that
   * order, as `c`, `?`, `Shift+ArrowDown` or `Ctrl+s`. A character that is typed takes Shift into
   * itself, so `?` is `?`, and Shift and `a` is `A`.
   */
  readonly keys: string
  /** What it does, as the `?` dialog says it. */
  readonly description: string
  /** Its heading in the `?` dialog. */
  readonly group: string
  readonly run: (event: KeyboardEvent) => void
  /** Whether it also works while a field is typed in: not unless asked. */
  readonly inFields?: boolean
}

/** The app's shortcuts. */
export interface ShortcutRegistry {
  /** Every shortcut registered, in the order they were. */
  readonly shortcuts: Readonly<ShallowRef<readonly Shortcut[]>>
  /** Registers `shortcut`, and gives back what removes it. Keys already taken are refused. */
  add(shortcut: Shortcut): () => void
}

const REGISTRY: InjectionKey<ShortcutRegistry> = Symbol('the shortcuts')

/** What has the keyboard while it is open: a dialog, a select's list or a menu. */
const OPEN = '[role="dialog"], [role="alertdialog"], [role="listbox"], [role="menu"]'

/** The keys a key pressed is, as a shortcut writes them. */
export function keysOf(event: KeyboardEvent): string {
  const typed = event.key.length === 1
  const modifiers = [
    event.ctrlKey && 'Ctrl',
    event.altKey && 'Alt',
    event.shiftKey && !typed && 'Shift',
    event.metaKey && 'Meta',
  ]
  return [...modifiers.filter(Boolean), event.key].join('+')
}

/** A key as the `?` dialog shows it, and as it is said where a screen reader would misread it. */
const NAMES: Readonly<Record<string, readonly [shown: string, said?: string]>> = {
  ArrowUp: ['↑', 'Up arrow'],
  ArrowDown: ['↓', 'Down arrow'],
  ArrowLeft: ['←', 'Left arrow'],
  ArrowRight: ['→', 'Right arrow'],
  PageUp: ['Page Up'],
  PageDown: ['Page Down'],
  Escape: ['Esc', 'Escape'],
  ' ': ['Space'],
  '?': ['?', 'Question mark'],
  '+': ['+', 'Plus'],
  '-': ['-', 'Minus'],
}

/** A key of a shortcut: as shown, and as said if not as shown. */
export interface KeyName {
  readonly shown: string
  readonly said: string | undefined
}

/** A shortcut's keys, each as shown and said: `Shift+ArrowDown` is Shift, then ↓. */
export function keyNames(keys: string): KeyName[] {
  return keys.split(/\+(?!$)/).map((key) => {
    const [shown, said] = NAMES[key] ?? [key]
    return { shown, said }
  })
}

/** Whether a key pressed at `target` is typed into a field. */
function inField(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ['INPUT', 'SELECT', 'TEXTAREA'].includes(target.tagName))
  )
}

/**
 * Makes the app's registry and provides it, listening for its keys on `target` until the calling
 * scope ends: the shell's, once.
 */
export function provideShortcuts(target: Window = window): ShortcutRegistry {
  const shortcuts = shallowRef<readonly Shortcut[]>([])

  function pressed(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing) return
    if (event.target instanceof Element && event.target.closest(OPEN) !== null) return
    const keys = keysOf(event)
    const shortcut = shortcuts.value.find((candidate) => candidate.keys === keys)
    if (shortcut === undefined || (shortcut.inFields !== true && inField(event.target))) return
    event.preventDefault()
    shortcut.run(event)
  }

  target.addEventListener('keydown', pressed)
  onScopeDispose(() => target.removeEventListener('keydown', pressed))

  const registry: ShortcutRegistry = {
    shortcuts,
    add(shortcut) {
      const taken = shortcuts.value.find((other) => other.keys === shortcut.keys)
      if (taken !== undefined) {
        throw new Error(`${shortcut.keys} is already the shortcut to “${taken.description}”`)
      }
      shortcuts.value = [...shortcuts.value, shortcut]
      return () => {
        shortcuts.value = shortcuts.value.filter((other) => other !== shortcut)
      }
    },
  }
  provide(REGISTRY, registry)
  return registry
}

/** The app's registry; throws where the shell, or a test, hasn't provided one. */
export function useShortcuts(): ShortcutRegistry {
  const registry = inject(REGISTRY, null)
  if (registry === null) throw new Error('no shortcuts here: the shell provides them')
  return registry
}

/**
 * Registers `shortcuts` until the calling component goes. Keys already taken throw, and then none
 * of `shortcuts` is kept.
 */
export function useShortcut(...shortcuts: Shortcut[]): void {
  const registry = useShortcuts()
  const removers: (() => void)[] = []
  const removeAll = () => removers.splice(0).forEach((remove) => remove())
  try {
    for (const shortcut of shortcuts) removers.push(registry.add(shortcut))
  } catch (error) {
    removeAll()
    throw error
  }
  onScopeDispose(removeAll)
}
