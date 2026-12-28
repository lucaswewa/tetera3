// Settings, Camera (P1.28), after microscope's test of its Camera settings: the camera's whole
// panel, its provider's settings too, written as they are typed, and read again as the camera is
// configured or a vendor feature is set; a panel that couldn't be read, read again on Try again; a
// small live image, which
// Display turns off; what holds the microscope while the camera's settings can't be changed, and
// nothing once it is free or the status is unknown; and a microscope with no camera, said.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { json } from '../../api/testing'
import { type } from '../../server-ui/testing'
import { press, until } from '../../ui/testing'
import { useLiveImagePreferences } from '../live-image'
import { Decoder, Observers } from '../live-image/testing'
import { EVERY, STALE } from '../status'
import { CAMERA_PANEL, SettingsService, button, control, mountSettings, statusOf } from './testing'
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
})

async function open(service = new SettingsService()): Promise<MountedSettings> {
  const m = await mountSettings(service, '/settings/camera')
  mounted.push(m)
  return m
}

/** The camera's section. */
const camera = (m: MountedSettings) => m.find('.camera')

/** The labels in the camera's panel, in order. */
const labels = (m: MountedSettings) =>
  [...camera(m).querySelectorAll('.panel-column label')].map((label) => label.textContent?.trim())

/** The notice that says what holds the microscope, if one does. */
const busy = (m: MountedSettings) => camera(m).querySelector('.busy .notice')

describe('the camera’s settings', () => {
  it('draws its whole panel, its provider’s settings too', async () => {
    const m = await open()
    await until(() => expect(labels(m)).toEqual(['Exposure', 'Gain', 'Width']))
    await until(() => expect(control(camera(m), 'Exposure').value).toBe('10'))
    const panel = camera(m).querySelector('.panel-column')
    expect(panel?.textContent).toContain('How long each frame is exposed.')
    expect(panel?.textContent).toContain('its settings are read when the server starts.')
    expect([...(panel?.querySelectorAll('h3') ?? [])].map((h) => h.textContent?.trim())).toEqual([
      'Camera',
      'Sensor',
    ])
  })

  it('writes a setting as it is typed, to the camera', async () => {
    const service = new SettingsService()
    const m = await open(service)
    const exposure = await until(() => control(camera(m), 'Exposure'))
    await until(() => expect(exposure.value).toBe('10'))
    type(exposure, '25')
    press(exposure, 'Enter')
    await until(() => expect(service.writes('camera', 'exposure')).toEqual([25]))
  })

  it('reads its panel again as the camera is configured', async () => {
    const service = new SettingsService()
    const m = await open(service)
    await until(() => expect(labels(m)).toEqual(['Exposure', 'Gain', 'Width']))
    await until(() => expect(service.hears('camera')).toBe(true))
    expect(service.reads('camera', 'manual_camera_settings')).toBe(1)
    service.values.camera!.manual_camera_settings = {
      elements: [CAMERA_PANEL.elements[0], CAMERA_PANEL.elements[1]],
    }
    service.event('camera', 'configured', { mode: 1 })
    await until(() => expect(labels(m)).toEqual(['Exposure', 'Gain']))
    expect(service.reads('camera', 'manual_camera_settings')).toBe(2)
  })

  it('reads its panel again as a vendor feature is set, which can change it', async () => {
    const service = new SettingsService()
    const m = await open(service)
    await until(() => expect(labels(m)).toEqual(['Exposure', 'Gain', 'Width']))
    await until(() => expect(service.hears('camera')).toBe(true))
    expect(service.reads('camera', 'manual_camera_settings')).toBe(1)
    service.values.camera!.manual_camera_settings = {
      elements: [CAMERA_PANEL.elements[0], CAMERA_PANEL.elements[1]],
    }
    service.event('camera', 'feature_set', { name: 'DeviceLinkThroughputLimit', value: 50e6 })
    await until(() => expect(labels(m)).toEqual(['Exposure', 'Gain']))
    expect(service.reads('camera', 'manual_camera_settings')).toBe(2)
  })

  it('says why its panel couldn’t be read, and reads it again on Try again', async () => {
    const service = new SettingsService()
    const read = 'GET /api/v1/camera/manual_camera_settings'
    const served = service.server.routes.get(read)
    service.server.routes.set(read, () => json({ detail: 'not_found: the camera has gone' }, 404))
    const m = await open(service)
    const notice = await until(() => {
      const found = camera(m).querySelector<HTMLElement>('.notice')
      expect(found?.textContent).toContain('Couldn’t read the camera’s settings')
      return found
    })
    expect(notice?.textContent).toContain('the camera has gone')
    if (served !== undefined) service.server.routes.set(read, served)
    button('Try again', camera(m)).click()
    await until(() => expect(labels(m)).toEqual(['Exposure', 'Gain', 'Width']))
    expect(camera(m).querySelector('.notice')).toBeNull()
  })

  it('says a microscope with no camera has none, and shows no image', async () => {
    const m = await open(new SettingsService({ camera: false }))
    await until(() => expect(camera(m).textContent?.trim()).toBe('This microscope has no camera.'))
    expect(camera(m).querySelector('.live-image')).toBeNull()
  })
})

describe('the small live image', () => {
  it('is the live image, small, and off where Display turned it off', async () => {
    const m = await open()
    const image = camera(m).querySelector<HTMLElement>('.image .live-image')
    expect(image).not.toBeNull()
    expect(image?.querySelector('[aria-label="The live image, small"]')).not.toBeNull()
    // The fake service serves no `preview`: the image says so.
    await until(() => expect(image?.dataset.status).toBe('none'))
    useLiveImagePreferences(m.pinia).streamOff = true
    await until(() => expect(image?.dataset.status).toBe('off'))
    expect(image?.textContent).toContain('The live image is turned off.')
    button('Turn it on', camera(m)).click()
    await until(() => expect(image?.dataset.status).toBe('none'))
    expect(useLiveImagePreferences(m.pinia).streamOff).toBe(false)
  })
})

describe('while the microscope is busy', () => {
  it('says what holds it, and what waits, until it is free', async () => {
    const service = new SettingsService()
    service.values.status!.status = statusOf('Moving the stage', 2)
    const m = await open(service)
    const notice = await until(() => {
      const found = busy(m)
      expect(found).not.toBeNull()
      return found
    })
    expect(notice?.textContent).toContain('The microscope is busy: Moving the stage')
    expect(notice?.textContent).toContain(
      'The camera’s settings that apply at once can’t be changed until it ends. 2 more wait.',
    )
    service.values.status!.status = statusOf('Moving the stage', 1)
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(busy(m)?.textContent).toContain('until it ends. One more waits.'))
    service.values.status!.status = statusOf()
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(busy(m)).toBeNull())
  })

  it('says nothing of it while the status is unknown', async () => {
    const service = new SettingsService()
    service.values.status!.status = statusOf('A capture')
    const m = await open(service)
    await until(() => expect(busy(m)?.textContent).toContain('The microscope is busy: A capture'))
    service.server.routes.set('GET /api/v1/status/status', () => json({ detail: 'No.' }, 500))
    await vi.advanceTimersByTimeAsync(STALE)
    await until(() => expect(busy(m)).toBeNull())
  })
})
