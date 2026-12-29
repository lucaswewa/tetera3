// Denoising in the live view (P3.12), against the fake service: the ISP's denoisers offered from
// `live_nodes`, each chosen as `preview`'s `live_node` with its schema's defaults, a parameter
// changed, none chosen by the property's reset, a refusal said with why, a node that failed and
// was taken out, and another kind of node in the live view.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mountWith, type Mounted } from '../../server-ui/testing'
import { press, until } from '../../ui/testing'
import { control } from '../settings/testing'
import LiveDenoising from './LiveDenoising.vue'
import { CalibrationService, text, type CalibrationParts } from './testing'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
const mounted: Mounted[] = []
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
})

/** The part, shown once the live view's node is read. */
async function show(parts: CalibrationParts = {}) {
  const service = new CalibrationService(parts)
  const m = mountWith(service, LiveDenoising)
  mounted.push(m)
  await until(() => expect(control<HTMLElement>(document.body, 'Denoiser')).toBeDefined())
  return { service, m }
}

/** Chooses `label` in the select labelled `name`, from the keyboard. */
async function choose(m: Mounted, name: string, label: string): Promise<void> {
  const trigger = control<HTMLElement>(document.body, name)
  press(trigger, 'Enter')
  const option = await until(() => {
    const found = m.all('[role="option"]').find((one) => text(one) === label)
    expect(found, label).toBeDefined()
    return found!
  })
  option.click()
}

describe('denoising in the live view', () => {
  it('offers none and the ISP’s two denoisers, and none is chosen', async () => {
    const { m } = await show()
    expect(text(control<HTMLElement>(document.body, 'Denoiser'))).toBe('None')
    press(control<HTMLElement>(document.body, 'Denoiser'), 'Enter')
    await until(() =>
      expect(m.all('[role="option"]').map(text)).toEqual([
        'None',
        'Bilateral filter',
        'Temporal mean',
      ]),
    )
  })

  it('chooses the temporal mean with its default window, and sets its window', async () => {
    const { service } = await show()
    await choose(mounted[0]!, 'Denoiser', 'Temporal mean')
    await until(() =>
      expect(service.writes('preview', 'live_node')).toEqual([
        { node: 'tetera.isp.temporal_mean', parameters: { window: 4 } },
      ]),
    )
    const window = await until(() => {
      const found = control(document.body, 'Frames averaged')
      expect(found.disabled).toBe(false)
      return found
    })
    expect(window.value).toBe('4')
    window.value = '8'
    window.dispatchEvent(new Event('input', { bubbles: true }))
    window.dispatchEvent(new Event('change', { bubbles: true }))
    press(window, 'Enter')
    await until(() =>
      expect(service.writes('preview', 'live_node').at(-1)).toEqual({
        node: 'tetera.isp.temporal_mean',
        parameters: { window: 8 },
      }),
    )
  })

  it('chooses the bilateral filter with its defaults, and none by the node’s reset', async () => {
    const { service, m } = await show()
    await choose(m, 'Denoiser', 'Bilateral filter')
    await until(() =>
      expect(service.writes('preview', 'live_node')).toEqual([
        { node: 'tetera.isp.bilateral', parameters: { sigma_spatial: 1, sigma_range: 0.02 } },
      ]),
    )
    await until(() => expect(control(document.body, 'Spatial σ').disabled).toBe(false))
    expect(control(document.body, 'Spatial σ').value).toBe('1')
    await choose(m, 'Denoiser', 'None')
    await until(() =>
      expect(service.server.requests('POST /api/v1/preview/live_node/reset')).toHaveLength(1),
    )
    await until(() => expect(text(control<HTMLElement>(document.body, 'Denoiser'))).toBe('None'))
    expect(service.writes('preview', 'live_node')).toHaveLength(1)
  })

  it('says the live view refused it, with why', async () => {
    const { service, m } = await show()
    service.refuse('preview', 'live_node', 'the live view has no camera to run it on')
    await choose(m, 'Denoiser', 'Temporal mean')
    await until(() =>
      expect(text(m.find('.error'))).toBe(
        'The live view refused it: the live view has no camera to run it on',
      ),
    )
  })

  it('says a denoiser that failed was taken out, with why', async () => {
    const { m } = await show({
      liveNodeError: { node: 'tetera.isp.bilateral', error: 'a frame of 12 bits was 16' },
    })
    await until(() =>
      expect(text(m.find('.notice'))).toContain(
        'tetera.isp.bilateral was taken out, and the live view goes on without it: a frame of 12 bits was 16',
      ),
    )
  })

  it('says another kind of node runs in the live view, which a denoiser replaces', async () => {
    const { m } = await show({ liveNode: { node: 'tetera.crop', parameters: {} } })
    await until(() =>
      expect(text(m.root)).toContain(
        'The live view runs another node now, tetera.crop: a denoiser chosen takes its place.',
      ),
    )
  })
})
