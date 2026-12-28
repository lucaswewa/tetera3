// The Settings tab (P1.28), after microscope's test of its Settings page: its sections listed in
// two groups, this browser's and the microscope's, the one shown marked; the section the address
// names, and Display without one or for one it doesn't know; the line under each section's
// heading, saying whose its settings are; and Simulation listed only while the service serves it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { until } from '../../ui/testing'
import { Decoder, Observers } from '../live-image/testing'
import { SettingsService, heading, link, mountSettings } from './testing'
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

async function open(service = new SettingsService(), path = '/settings'): Promise<MountedSettings> {
  const m = await mountSettings(service, path)
  mounted.push(m)
  return m
}

/** The pane's groups: each one's title, and the titles of its links. */
const pane = (m: MountedSettings) =>
  m.all('.pane .group').map((group) => ({
    title: group.querySelector('h2')?.textContent?.trim(),
    links: [...group.querySelectorAll('a')].map((a) => a.textContent?.trim()),
  }))

/** The links marked as the section shown. */
const current = (m: MountedSettings) =>
  m.all('.pane [aria-current="page"]').map((a) => a.textContent?.trim())

/** The line under the section's heading. */
const kept = (m: MountedSettings) => m.find('.section .kept').textContent?.trim()

describe('the Settings tab', () => {
  it('lists its sections in two groups, this browser’s first, and shows Display', async () => {
    const m = await open()
    await until(() =>
      expect(pane(m)).toEqual([
        { title: 'This browser', links: ['Display', 'Stage control'] },
        {
          title: 'The microscope',
          links: ['Stage', 'Camera', 'Camera–stage mapping', 'Calibration', 'Simulation', 'System'],
        },
      ]),
    )
    const title = m.find('h1')
    expect(title.textContent).toBe('Settings')
    expect(title.classList.contains('visually-hidden')).toBe(true)
    expect(m.find('nav').getAttribute('aria-label')).toBe('Settings’ sections')
    expect(heading(m)).toBe('Display')
    expect(current(m)).toEqual(['Display'])
    expect(kept(m)).toBe('Kept in this browser, for it alone.')
  })

  it('shows the section a link names, and puts it in the address', async () => {
    const m = await open()
    await until(() => expect(pane(m)[1]?.links).toContain('Camera'))
    link(m, 'Camera').click()
    await until(() => expect(heading(m)).toBe('Camera'))
    expect(m.router.currentRoute.value.fullPath).toBe('/settings/camera')
    expect(current(m)).toEqual(['Camera'])
    expect(kept(m)).toBe('Kept by the microscope, for everyone who uses it.')
    link(m, 'Stage control').click()
    await until(() => expect(heading(m)).toBe('Stage control'))
    expect(m.router.currentRoute.value.fullPath).toBe('/settings/stage-control')
    expect(kept(m)).toBe('Kept in this browser, for it alone.')
  })

  it('opens at the section the address names', async () => {
    const m = await open(new SettingsService(), '/settings/system')
    expect(heading(m)).toBe('System')
    expect(current(m)).toEqual(['System'])
  })

  it('shows Display for a section it doesn’t know', async () => {
    const m = await open(new SettingsService(), '/settings/mapping')
    expect(heading(m)).toBe('Display')
    expect(current(m)).toEqual(['Display'])
  })

  it('lists Simulation only while the service serves it', async () => {
    const m = await open(new SettingsService({ simulation: false }))
    await until(() =>
      expect(pane(m)[1]?.links).toEqual([
        'Stage',
        'Camera',
        'Camera–stage mapping',
        'Calibration',
        'System',
      ]),
    )
    expect(pane(m)[0]?.links).toEqual(['Display', 'Stage control'])
  })

  it('says, at its address, that a microscope the service doesn’t simulate isn’t', async () => {
    const m = await open(new SettingsService({ simulation: false }), '/settings/simulation')
    expect(heading(m)).toBe('Simulation')
    await until(() =>
      expect(m.find('.section').textContent).toContain(
        'This microscope isn’t simulated: the service serves no simulation.',
      ),
    )
  })
})
