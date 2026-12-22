// The shell, mounted as the app mounts it: the rail and its tabs, by pointer and by Shift+↑ and
// Shift+↓; the `?` dialog and the shortcuts a tab adds; the connection's banner; the narrow
// window's warning; the theme's switch; the window's title; the focus after a change of tab; the
// skip button; and the status indicator's place.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, h, nextTick } from 'vue'
import { LOOK_KEY } from '../theme/theme'
import { settle, until } from '../ui/testing'
import { useShortcut } from './shortcuts'
import { TAB_IDS, tabNamed } from './tabs'
import { mountShell, type MountedShell, type ShellOptions } from './testing'

const mounted: MountedShell[] = []
afterEach(() => {
  mounted.splice(0).forEach((m) => m.unmount())
  run.mockClear()
  document.body.innerHTML = ''
  localStorage.clear()
  delete document.documentElement.dataset.theme
})

async function shell(path?: string, options?: ShellOptions): Promise<MountedShell> {
  const m = await mountShell(path, options)
  mounted.push(m)
  return m
}

/** A key pressed down at `target`, as the keyboard sends it, once Vue has caught up. */
async function press(key: string, init: KeyboardEventInit = {}, target: EventTarget = window) {
  const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init })
  target.dispatchEvent(event)
  await settle()
  return event
}

const shift = { shiftKey: true }
const links = (selector = '') => [
  ...document.querySelectorAll<HTMLAnchorElement>(`nav ${selector} a`),
]
const link = (id: string) => document.querySelector<HTMLAnchorElement>(`nav a[data-tab="${id}"]`)!
const current = () => links().filter((a) => a.getAttribute('aria-current') === 'page')
const heading = () => document.querySelector('main h1')?.textContent

/** A tab of the test's own, at `/test`, with a button and a field, and a shortcut while shown. */
const run = vi.fn()
const FEATURE = {
  path: '/test',
  name: 'test',
  component: defineComponent(() => {
    useShortcut({ keys: 'k', description: 'Do the test’s thing', group: 'Test', run })
    return () => [
      h('h1', 'Test'),
      h('button', { id: 'in-tab' }, 'In the tab'),
      h('input', { id: 'field' }),
    ]
  }),
}

describe('the rail', () => {
  it('lists the working tabs at the top and the rest at the bottom, as links', async () => {
    await shell('/view')
    const nav = document.querySelector('nav')
    expect(nav?.getAttribute('aria-label')).toBe('Tabs')
    expect(links('.top').map((a) => a.textContent?.trim())).toEqual([
      'View',
      'Control',
      'Slide Scan',
      'Sequence',
      'Gallery',
      'Workspace',
    ])
    expect(links('.bottom').map((a) => a.textContent?.trim())).toEqual([
      'Settings',
      'Logging',
      'About',
      'Power',
    ])
    expect(links().map((a) => a.getAttribute('href'))).toEqual(TAB_IDS.map((id) => `/${id}`))
    expect(document.querySelectorAll('nav a svg[aria-hidden="true"]')).toHaveLength(10)
  })

  it('marks the tab shown, on any of its sections too', async () => {
    const m = await shell('/control')
    expect(current().map((a) => a.dataset.tab)).toEqual(['control'])
    await m.router.push('/settings/display')
    await until(() => expect(current().map((a) => a.dataset.tab)).toEqual(['settings']))
    await m.router.push('/test-nothing')
    await until(() => expect(current().map((a) => a.dataset.tab)).toEqual(['view']))
  })

  it('shows a tab when its link is pressed', async () => {
    const m = await shell('/view')
    for (const id of ['logging', 'slide-scan', 'power']) {
      link(id).click()
      await until(() => expect(m.router.currentRoute.value.name).toBe(id))
      await until(() => expect(current().map((a) => a.dataset.tab)).toEqual([id]))
      expect(document.querySelector('main')?.getAttribute('aria-label')).toBe(tabNamed(id)?.label)
      expect(heading()).toBe(tabNamed(id)?.label)
    }
  })
})

describe('Shift+↓ and Shift+↑', () => {
  it('go to the next tab and the one before, through all, round the ends', async () => {
    const m = await shell('/view')
    const seen: unknown[] = []
    for (let i = 0; i < TAB_IDS.length; i++) {
      await press('ArrowDown', shift)
      seen.push(m.router.currentRoute.value.name)
    }
    expect(seen).toEqual([...TAB_IDS.slice(1), 'view'])
    await press('ArrowUp', shift)
    expect(m.router.currentRoute.value.name).toBe('power')
    await press('ArrowUp', shift)
    expect(m.router.currentRoute.value.name).toBe('about')
  })

  it('go to an end from a route that is no tab’s', async () => {
    const m = await shell('/test', { routes: [FEATURE] })
    await press('ArrowDown', shift)
    expect(m.router.currentRoute.value.name).toBe('view')
    await m.router.push('/test')
    await press('ArrowUp', shift)
    expect(m.router.currentRoute.value.name).toBe('power')
  })

  it('claim the press, and leave the arrows alone without Shift, with more, or in a field', async () => {
    const m = await shell('/test', { routes: [FEATURE] })
    await m.router.push('/view')
    expect((await press('ArrowDown')).defaultPrevented).toBe(false)
    await press('ArrowDown', { shiftKey: true, ctrlKey: true })
    await press('ArrowDown', { shiftKey: true, altKey: true })
    expect(m.router.currentRoute.value.name).toBe('view')
    await m.router.push('/test')
    await press('ArrowDown', shift, document.getElementById('field')!)
    expect(m.router.currentRoute.value.name).toBe('test')
    expect((await press('ArrowDown', shift)).defaultPrevented).toBe(true)
    expect(m.router.currentRoute.value.name).toBe('view')
  })
})

describe('the ? dialog', () => {
  const dialog = () => document.querySelector<HTMLElement>('[role="dialog"]')

  /** The dialog's groups: each heading, and its shortcuts as their keys shown and said. */
  function listed() {
    return [...dialog()!.querySelectorAll('.group')].map((section) => ({
      group: section.querySelector('h3')?.textContent,
      shortcuts: [...section.querySelectorAll('dt')].map((keys) => {
        const each = [...keys.querySelectorAll('kbd')].map((kbd) => {
          const shown = kbd.querySelector('[aria-hidden="true"]')?.textContent ?? kbd.textContent
          const said = kbd.querySelector('.visually-hidden')?.textContent
          return said === undefined ? shown : `${shown} (${said})`
        })
        return `${each.join(' + ')}: ${keys.nextElementSibling?.textContent}`
      }),
    }))
  }

  it('lists every shortcut by group, a tab’s while it is shown, and closes', async () => {
    const m = await shell('/test', { routes: [FEATURE] })
    await press('?', shift)
    await until(() => expect(dialog()).not.toBeNull())
    expect(dialog()!.querySelector('h2')?.textContent).toBe('Keyboard shortcuts')
    expect(listed()).toEqual([
      {
        group: 'Tabs',
        shortcuts: ['Shift + ↓ (Down arrow): The next tab', 'Shift + ↑ (Up arrow): The tab before'],
      },
      { group: 'Help', shortcuts: ['? (Question mark): These shortcuts'] },
      { group: 'Test', shortcuts: ['k: Do the test’s thing'] },
    ])
    // A dialog has the keyboard: the tab's shortcut and the arrows are left to it.
    await press('k', {}, dialog()!.querySelector('button')!)
    await press('ArrowDown', shift, dialog()!.querySelector('button')!)
    expect(run).not.toHaveBeenCalled()
    expect(m.router.currentRoute.value.name).toBe('test')
    const close = [...dialog()!.querySelectorAll('button')].find(
      (b) => b.textContent?.trim() === 'Close',
    )
    close!.click()
    await until(() => expect(dialog()).toBeNull())
    await m.router.push('/view')
    await press('?', shift)
    await until(() => expect(dialog()).not.toBeNull())
    expect(listed().map((g) => g.group)).toEqual(['Tabs', 'Help'])
  })

  it('runs a tab’s shortcut while the tab is shown, and not after', async () => {
    const m = await shell('/test', { routes: [FEATURE] })
    await press('k')
    expect(run).toHaveBeenCalledOnce()
    await m.router.push('/view')
    await press('k')
    expect(run).toHaveBeenCalledOnce()
  })

  it('isn’t opened by ? typed in a field', async () => {
    await shell('/test', { routes: [FEATURE] })
    await press('?', shift, document.getElementById('field')!)
    expect(dialog()).toBeNull()
  })
})

describe('the connection’s banner', () => {
  const alert = () => document.querySelector<HTMLElement>('main [role="alert"]')

  it('is away while connected, a warning while reconnecting and a failure once lost', async () => {
    const m = await shell('/view')
    expect(alert()).toBeNull()
    m.connection.value = 'reconnecting'
    await until(() => expect(alert()?.textContent).toContain('Reconnecting to the microscope…'))
    const first = alert()
    expect(first?.classList).toContain('warning')
    m.connection.value = 'lost'
    await until(() =>
      expect(alert()?.textContent).toContain('Lost the connection to the microscope'),
    )
    expect(alert()?.classList).toContain('danger')
    // One alert, changed, so a screen reader hears each change once.
    expect(alert()).toBe(first)
    expect(document.querySelectorAll('[role="alert"]')).toHaveLength(1)
    m.connection.value = 'connected'
    await until(() => expect(alert()).toBeNull())
  })

  it('is above the tab, which stays', async () => {
    const m = await shell('/test', { routes: [FEATURE] })
    m.connection.value = 'lost'
    await until(() => expect(alert()).not.toBeNull())
    const banner = document.querySelector('.connection-banner')!
    const view = document.querySelector('.view')!
    expect(banner.compareDocumentPosition(view) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect(heading()).toBe('Test')
  })
})

describe('the narrow window’s warning', () => {
  it('is a note above the tab, which the stylesheet shows in a narrow window', async () => {
    await shell('/view')
    const note = document.querySelector('main [role="note"]')
    expect(note?.textContent).toContain('This window is too narrow')
    expect(note?.classList).toContain('narrow')
  })
})

describe('the theme’s switch', () => {
  const button = () => document.querySelector<HTMLButtonElement>('nav .theme-switch')!

  it('turns the scheme in use over, and keeps it', async () => {
    await shell('/view')
    expect(button().getAttribute('aria-label')).toBe('Use the dark theme')
    button().click()
    await until(() => expect(button().getAttribute('aria-label')).toBe('Use the light theme'))
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(JSON.parse(localStorage.getItem(LOOK_KEY) ?? '{}')).toMatchObject({ theme: 'dark' })
    button().click()
    await until(() => expect(document.documentElement.dataset.theme).toBe('light'))
    expect(JSON.parse(localStorage.getItem(LOOK_KEY) ?? '{}')).toMatchObject({ theme: 'light' })
  })

  it('starts from the theme kept', async () => {
    localStorage.setItem(LOOK_KEY, '{"theme":"dark","accent":"fern"}')
    await shell('/view')
    expect(button().getAttribute('aria-label')).toBe('Use the light theme')
    button().click()
    await until(() => expect(document.documentElement.dataset.theme).toBe('light'))
    expect(JSON.parse(localStorage.getItem(LOOK_KEY) ?? '{}')).toEqual({
      theme: 'light',
      accent: 'fern',
    })
  })
})

describe('the window’s title', () => {
  it('is the tab’s', async () => {
    const m = await shell('/control', { routes: [FEATURE] })
    expect(document.title).toBe('Control – Tetera')
    await m.router.push('/slide-scan')
    await until(() => expect(document.title).toBe('Slide Scan – Tetera'))
    await m.router.push('/test')
    await until(() => expect(document.title).toBe('Tetera'))
  })
})

describe('the focus after a change of tab', () => {
  it('follows the tab chosen, from the rail', async () => {
    await shell('/view')
    link('view').focus()
    await press('ArrowDown', shift, link('view'))
    await until(() => expect(document.activeElement).toBe(link('control')))
  })

  it('goes to the new tab when it went with the old one', async () => {
    const m = await shell('/test', { routes: [FEATURE] })
    document.getElementById('in-tab')!.focus()
    await press('ArrowDown', shift, document.getElementById('in-tab')!)
    await until(() => expect(m.router.currentRoute.value.name).toBe('view'))
    const main = document.querySelector('main')!
    await until(() => expect(document.activeElement).toBe(main))
    expect(main.getAttribute('aria-label')).toBe('View')
  })

  it('stays where it is otherwise', async () => {
    const m = await shell('/view')
    const theme = document.querySelector<HTMLButtonElement>('nav .theme-switch')!
    theme.focus()
    await press('ArrowDown', shift, theme)
    await until(() => expect(m.router.currentRoute.value.name).toBe('control'))
    await nextTick()
    expect(document.activeElement).toBe(theme)
  })
})

describe('the skip button', () => {
  it('is first, and gives the focus to the tab', async () => {
    await shell('/gallery')
    const first = document.querySelector('.shell')?.firstElementChild
    expect(first?.textContent).toBe('Skip to the tab')
    ;(first as HTMLButtonElement).click()
    expect(document.activeElement).toBe(document.querySelector('main'))
  })
})

describe('the status indicator’s place', () => {
  it('draws what is provided at the rail’s foot, below the theme’s switch', async () => {
    const status = defineComponent(() => () => h('button', { id: 'status' }, 'All well'))
    await shell('/view', { status })
    const place = document.querySelector('nav [data-place="status"]')
    expect(place?.querySelector('#status')?.textContent).toBe('All well')
    const theme = document.querySelector('nav .theme-switch')!
    expect(theme.compareDocumentPosition(place!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  it('is empty while nothing is', async () => {
    await shell('/view')
    expect(document.querySelector('nav [data-place="status"]')?.children).toHaveLength(0)
  })
})
