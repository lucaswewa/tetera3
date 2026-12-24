// Settings, Display (P1.28), after microscope's test of its Display settings: the theme chosen, the
// computer's own again, and one the rail's switch set shown; an accent of the nine, in its three
// groups, chosen, and the whole page taking it; the live image turned off, and the small one in
// Camera off too; each kept in this browser as its store keeps it, and shown as kept on opening.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { press, until } from '../../ui/testing'
import { LOOK_KEY } from '../../theme/theme'
import { useLook } from '../../theme/store'
import { PREFERENCES_KEY, useLiveImagePreferences } from '../live-image'
import { Decoder, Observers } from '../live-image/testing'
import { SettingsService, control, mountSettings } from './testing'
import type { MountedSettings } from './testing'

const mounted: MountedSettings[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  localStorage.clear()
  new Decoder()
  new Observers()
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
  document.body.innerHTML = ''
  delete document.documentElement.dataset.theme
  delete document.documentElement.dataset.accent
})

async function open(path = '/settings/display'): Promise<MountedSettings> {
  const m = await mountSettings(new SettingsService(), path)
  mounted.push(m)
  return m
}

/** What is kept as `key`, read. */
const keptAs = (key: string): unknown => JSON.parse(localStorage.getItem(key) ?? 'null')

/** The theme's select. */
const theme = (m: MountedSettings) => control<HTMLElement>(m.find('.display'), 'Theme')

/** Chooses `label` in the theme's select. */
async function chooseTheme(m: MountedSettings, label: string): Promise<void> {
  press(theme(m), 'Enter')
  const option = await until(() => {
    const found = m.all('[role="option"]').find((one) => one.textContent?.trim() === label)
    expect(found, label).toBeDefined()
    return found
  })
  option?.click()
  await until(() => expect(theme(m).textContent?.trim()).toBe(label))
}

/** The accents' radio buttons, by the name beside each. */
const accents = (m: MountedSettings) =>
  m.all<HTMLInputElement>('.accent input[type="radio"]').map((radio) => ({
    name: radio.closest('label')?.textContent?.trim(),
    radio,
  }))

/** The accent's radio button named `name`. */
function accent(m: MountedSettings, name: string): HTMLInputElement {
  const found = accents(m).find((one) => one.name === name)
  if (found === undefined) throw new Error(`no accent ${name}`)
  return found.radio
}

/** The switch that turns the live image off. */
const streamSwitch = (m: MountedSettings) =>
  control<HTMLButtonElement>(m.find('.display'), 'Turn the live image off')

describe('the theme', () => {
  it('follows the computer at first, and is kept dark, light or the computer’s as chosen', async () => {
    const m = await open()
    expect(theme(m).textContent?.trim()).toBe('As the computer is')
    expect(document.documentElement.dataset.theme).toBeUndefined()
    press(theme(m), 'Enter')
    const options = await until(() => {
      const found = m.all('[role="option"]').map((one) => one.textContent?.trim())
      expect(found).toHaveLength(3)
      return found
    })
    expect(options).toEqual(['As the computer is', 'Light', 'Dark'])
    press(theme(m), 'Escape')
    await chooseTheme(m, 'Dark')
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(keptAs(LOOK_KEY)).toEqual({ theme: 'dark', accent: 'magenta' })
    await chooseTheme(m, 'As the computer is')
    expect(document.documentElement.dataset.theme).toBeUndefined()
    expect(keptAs(LOOK_KEY)).toEqual({ theme: 'system', accent: 'magenta' })
  })

  it('shows the theme the rail’s switch set', async () => {
    const m = await open()
    useLook(m.pinia).theme = 'light'
    await until(() => expect(theme(m).textContent?.trim()).toBe('Light'))
  })
})

describe('the accent', () => {
  it('offers the nine in three groups, the default chosen and said', async () => {
    const m = await open()
    const groups = m.all('.accent .group').map((group) => ({
      title: group.querySelector('legend')?.textContent?.trim(),
      accents: [...group.querySelectorAll('label')].map((label) => label.textContent?.trim()),
    }))
    expect(groups).toEqual([
      { title: 'Magentas', accents: ['Magenta (default)', 'Amaranth purple', 'Chinese violet'] },
      { title: 'Greens', accents: ['Fern green', 'Mantis', 'Hunter green'] },
      { title: 'Blues', accents: ['Midnight blue', 'Dusk blue', 'Harbor blue'] },
    ])
    expect(m.find('.accent > legend').textContent?.trim()).toBe('Accent')
    // One group of radio buttons, so that the arrow keys go from each to the next.
    expect(new Set(accents(m).map((one) => one.radio.name)).size).toBe(1)
    expect(
      accents(m)
        .filter((one) => one.radio.checked)
        .map((one) => one.name),
    ).toEqual(['Magenta (default)'])
    // Each swatch is its accent's colour, and says nothing more than the name beside it.
    const swatches = m.all('.accent .swatch')
    expect(swatches.map((swatch) => swatch.dataset.accent)).toEqual([
      'magenta',
      'amaranth',
      'violet',
      'fern',
      'mantis',
      'hunter',
      'midnight',
      'dusk',
      'harbor',
    ])
    expect(swatches.every((swatch) => swatch.getAttribute('aria-hidden') === 'true')).toBe(true)
  })

  it('takes the one chosen for the whole page, and keeps it', async () => {
    const m = await open()
    accent(m, 'Fern green').click()
    await until(() => expect(document.documentElement.dataset.accent).toBe('fern'))
    expect(keptAs(LOOK_KEY)).toEqual({ theme: 'system', accent: 'fern' })
    expect(useLook(m.pinia).accent).toBe('fern')
    expect(accent(m, 'Fern green').checked).toBe(true)
    expect(accent(m, 'Magenta (default)').checked).toBe(false)
  })

  it('shows the one set elsewhere', async () => {
    const m = await open()
    useLook(m.pinia).accent = 'dusk'
    await until(() => expect(accent(m, 'Dusk blue').checked).toBe(true))
    expect(accent(m, 'Magenta (default)').checked).toBe(false)
  })
})

describe('the live image', () => {
  it('is turned off and kept off, and the small one in Camera is off too', async () => {
    const m = await open()
    const toggle = streamSwitch(m)
    expect(toggle.getAttribute('role')).toBe('switch')
    expect(toggle.getAttribute('aria-checked')).toBe('false')
    toggle.click()
    await until(() => expect(streamSwitch(m).getAttribute('aria-checked')).toBe('true'))
    expect(useLiveImagePreferences(m.pinia).streamOff).toBe(true)
    expect(keptAs(PREFERENCES_KEY)).toMatchObject({ streamOff: true })
    await m.router.push('/settings/camera')
    await until(() => expect(m.find('.camera .live-image').getAttribute('data-status')).toBe('off'))
    expect(m.find('.camera .live-image').textContent).toContain('The live image is turned off.')
  })
})

describe('as it opens', () => {
  it('shows what this browser kept', async () => {
    localStorage.setItem(LOOK_KEY, JSON.stringify({ theme: 'dark', accent: 'harbor' }))
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ streamOff: true, fit: 'fit' }))
    const m = await open()
    expect(theme(m).textContent?.trim()).toBe('Dark')
    expect(accent(m, 'Harbor blue').checked).toBe(true)
    expect(streamSwitch(m).getAttribute('aria-checked')).toBe('true')
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(document.documentElement.dataset.accent).toBe('harbor')
  })
})
