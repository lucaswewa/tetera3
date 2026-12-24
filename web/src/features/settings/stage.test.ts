// Settings, Stage control and Stage (P1.28), after microscope's test of its Stage settings: this
// browser's steps, typed and kept, one out of range refused, and the way its presses go turned
// and kept, as the Control tab reads them; and apart from them, the stage's own axes, counted the
// other way for everyone, written to its frame and refused in its words, this browser's presses
// left as they were; its own settings, as it describes them; what couldn't be read, read again at
// once on Try again; and a microscope with no stage, said.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { json } from '../../api/testing'
import { type } from '../../server-ui/testing'
import { press, until } from '../../ui/testing'
import { CONTROL_PREFERENCES_KEY, useControlPreferences } from '../control'
import { Decoder, Observers } from '../live-image/testing'
import { SettingsService, button, control, mountSettings } from './testing'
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

async function open(path: string, service = new SettingsService()): Promise<MountedSettings> {
  const m = await mountSettings(service, path)
  mounted.push(m)
  return m
}

/** What is kept as `key`, read. */
const keptAs = (key: string): unknown => JSON.parse(localStorage.getItem(key) ?? 'null')

/** The fieldset whose legend is `legend`. */
function fieldset(m: MountedSettings, legend: string): HTMLFieldSetElement {
  const found = m
    .all<HTMLFieldSetElement>('fieldset')
    .find((set) => set.querySelector('legend')?.textContent?.trim() === legend)
  if (found === undefined) throw new Error(`no fieldset ${legend}`)
  return found
}

/** Whether each axis's switch in `set` is on. */
const turned = (set: HTMLFieldSetElement) =>
  ['x', 'y', 'z'].map((axis) => control<HTMLButtonElement>(set, axis).getAttribute('aria-checked'))

/** The stage's axes, once it has said which way each counts: their switches can be turned. */
function axesRead(m: MountedSettings): Promise<HTMLFieldSetElement> {
  return until(() => {
    const set = fieldset(m, 'Counted the other way')
    expect(control<HTMLButtonElement>(set, 'x').disabled).toBe(false)
    return set
  })
}

/** Types `text` into `input`, and commits it. */
function enter(input: HTMLInputElement, text: string): void {
  type(input, text)
  press(input, 'Enter')
}

describe('Stage control', () => {
  it('shows the Control tab’s steps, and keeps one typed', async () => {
    const m = await open('/settings/stage-control')
    const steps = fieldset(m, 'Step per press')
    expect(['x', 'y', 'z'].map((axis) => control(steps, axis).value)).toEqual(['100', '100', '5'])
    expect(steps.textContent).toContain('From 0.1 to 10,000 µm. Along z, a notch of the wheel')
    enter(control(steps, 'x'), '250')
    await until(() => expect(useControlPreferences(m.pinia).steps.x).toBe(250))
    expect(keptAs(CONTROL_PREFERENCES_KEY)).toEqual({
      steps: { x: 250, y: 100, z: 5 },
      invert: { x: false, y: false, z: false },
    })
  })

  it('refuses a step out of range, and keeps the one it had', async () => {
    const m = await open('/settings/stage-control')
    const steps = fieldset(m, 'Step per press')
    const z = control(steps, 'z')
    enter(z, '0.01')
    await until(() => expect(z.getAttribute('aria-invalid')).toBe('true'))
    expect(steps.textContent).toContain('At least 0.1')
    enter(z, '20000')
    await until(() => expect(steps.textContent).toContain('At most 10000'))
    expect(useControlPreferences(m.pinia).steps.z).toBe(5)
    expect(localStorage.getItem(CONTROL_PREFERENCES_KEY)).toBeNull()
  })

  it('turns the way a press moves an axis, and keeps it', async () => {
    const m = await open('/settings/stage-control')
    const invert = fieldset(m, 'A press moves the other way')
    expect(turned(invert)).toEqual(['false', 'false', 'false'])
    control<HTMLButtonElement>(invert, 'y').click()
    await until(() => expect(turned(invert)).toEqual(['false', 'true', 'false']))
    const preferences = useControlPreferences(m.pinia)
    expect(preferences.invert).toEqual({ x: false, y: true, z: false })
    expect(preferences.signedSteps()).toEqual({ x: 100, y: -100, z: 5 })
    expect(keptAs(CONTROL_PREFERENCES_KEY)).toMatchObject({
      invert: { x: false, y: true, z: false },
    })
  })

  it('shows what this browser kept, as it opens', async () => {
    localStorage.setItem(
      CONTROL_PREFERENCES_KEY,
      JSON.stringify({ steps: { x: 12.5, y: 40, z: 0.5 }, invert: { x: true, y: false, z: true } }),
    )
    const m = await open('/settings/stage-control')
    const steps = fieldset(m, 'Step per press')
    expect(['x', 'y', 'z'].map((axis) => control(steps, axis).value)).toEqual(['12.5', '40', '0.5'])
    expect(turned(fieldset(m, 'A press moves the other way'))).toEqual(['true', 'false', 'true'])
  })
})

describe('Stage', () => {
  it('counts an axis the other way for everyone, and leaves this browser’s presses', async () => {
    const service = new SettingsService()
    const m = await open('/settings/stage', service)
    const axes = await axesRead(m)
    expect(turned(axes)).toEqual(['false', 'false', 'false'])
    control<HTMLButtonElement>(axes, 'z').click()
    await until(() =>
      expect(service.writes('stage', 'axis_inverted')).toEqual([{ x: false, y: false, z: true }]),
    )
    await until(() => expect(turned(axes)).toEqual(['false', 'false', 'true']))
    expect(service.values.stage?.axis_inverted).toEqual({ x: false, y: false, z: true })
    // This browser's presses are Stage control's, and as they were.
    expect(localStorage.getItem(CONTROL_PREFERENCES_KEY)).toBeNull()
    expect(useControlPreferences(m.pinia).invert).toEqual({ x: false, y: false, z: false })
  })

  it('shows an axis counted the other way as the stage says it', async () => {
    const service = new SettingsService()
    service.values.stage!.axis_inverted = { x: true, y: false, z: false }
    const m = await open('/settings/stage', service)
    const axes = await axesRead(m)
    expect(turned(axes)).toEqual(['true', 'false', 'false'])
  })

  it('says why the stage refused it, and shows the axis as it was', async () => {
    const service = new SettingsService()
    service.refuse('stage', 'axis_inverted', 'the stage is moving')
    const m = await open('/settings/stage', service)
    const axes = await axesRead(m)
    control<HTMLButtonElement>(axes, 'x').click()
    const said = await until(() => m.find('.stage [role="alert"]'))
    expect(said.textContent).toContain('The stage refused it:')
    expect(said.textContent).toContain('the stage is moving')
    expect(axes.getAttribute('aria-describedby')).toBe(said.id)
    await axesRead(m)
    expect(turned(axes)).toEqual(['false', 'false', 'false'])
  })

  it('says why it couldn’t read them, and reads them again at once on Try again', async () => {
    const service = new SettingsService()
    const read = 'GET /api/v1/stage/axis_inverted'
    const served = service.server.routes.get(read)
    service.server.routes.set(read, () => json({ detail: 'The stage is busy.' }, 500))
    const m = await open('/settings/stage', service)
    const notice = await until(() => m.find('.stage .notice'))
    expect(notice.textContent).toContain('Couldn’t read which way they count')
    if (served !== undefined) service.server.routes.set(read, served)
    const asked = service.reads('stage', 'axis_inverted')
    const clicked = performance.now()
    button('Try again', notice).click()
    await until(() => expect(service.reads('stage', 'axis_inverted')).toBe(asked + 1))
    // At once, not at the next of the reads that follow it each second.
    expect(performance.now() - clicked).toBeLessThan(100)
    const axes = await axesRead(m)
    expect(turned(axes)).toEqual(['false', 'false', 'false'])
    expect(m.all('.stage .notice')).toHaveLength(0)
  })

  it('draws the stage’s own settings, which are read as the server starts', async () => {
    const m = await open('/settings/stage')
    const own = await until(() => {
      const found = m.find('section[aria-labelledby="settings-stage-own"]')
      expect(found.textContent).toContain('Travel from')
      return found
    })
    expect(own.querySelector('h3')?.textContent).toBe('Its own settings')
    expect(own.textContent).toContain('They are read when the server starts')
    expect(own.querySelector('h4')?.textContent?.trim()).toBe('X')
  })

  it('says a microscope with no stage has none', async () => {
    const m = await open('/settings/stage', new SettingsService({ stage: false }))
    await until(() =>
      expect(m.find('.stage').textContent?.trim()).toBe('This microscope has no stage.'),
    )
    expect(m.all('.stage fieldset')).toHaveLength(0)
  })
})
