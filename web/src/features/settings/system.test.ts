// Settings, System (P1.28): where the server keeps its data and the port it listens on, read only;
// a port not said yet; why they couldn't be read, and Try again, the newest read winning whatever
// order the answers come in; read again once the connection is back, as after a restart; and a
// service that doesn't say, said.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LONGEST_CONTACT_RETRY, useConnectionStore } from '../../api'
import { json, timeUntil } from '../../api/testing'
import { until } from '../../ui/testing'
import { Decoder, Observers } from '../live-image/testing'
import { SettingsService, button, mountSettings } from './testing'
import type { MountedSettings, SettingsParts } from './testing'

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
  const m = await mountSettings(service, '/settings/system')
  mounted.push(m)
  return m
}

/** The system's section. */
const system = (m: MountedSettings) => m.find('.system')

/** What the section says of `fact`: `data-root` or `port`. */
const fact = (m: MountedSettings, name: 'data-root' | 'port') =>
  system(m).querySelector(`dd.${name}`)?.textContent?.trim()

/** The data root's read, answered as a test says: each answer waits for its own. */
function heldReads(service: SettingsService): ((dataRoot: string) => void)[] {
  const waiting: ((dataRoot: string) => void)[] = []
  service.server.routes.set(
    'GET /api/v1/system/data_root',
    () => new Promise<Response>((answer) => waiting.push((dataRoot) => answer(json(dataRoot)))),
  )
  return waiting
}

describe('the system', () => {
  it('shows where the server keeps its data and its port, read only', async () => {
    const m = await open()
    await until(() => expect(fact(m, 'data-root')).toBe('C:\\ProgramData\\Tetera'))
    expect(fact(m, 'port')).toBe('5000')
    const terms = [...system(m).querySelectorAll('dt')].map((dt) => dt.textContent?.trim())
    expect(terms).toEqual(['Data root', 'Port'])
    expect(system(m).querySelectorAll('input, button, select, textarea')).toHaveLength(0)
    expect(system(m).textContent).toContain('change them there, and start it again.')
  })

  it('says a port not said yet', async () => {
    const service = new SettingsService()
    service.values.system!.port = null
    const m = await open(service)
    await until(() => expect(fact(m, 'port')).toBe('Not said yet'))
  })

  it('says why they couldn’t be read, and reads them again on Try again', async () => {
    const service = new SettingsService()
    const read = 'GET /api/v1/system/data_root'
    const served = service.server.routes.get(read)
    service.server.routes.set(read, () => json({ detail: 'The disk is asleep.' }, 500))
    const m = await open(service)
    const notice = await until(() => {
      const found = system(m).querySelector<HTMLElement>('.notice')
      expect(found?.textContent).toContain('Couldn’t read the system')
      return found
    })
    expect(notice?.textContent).toContain('The disk is asleep.')
    if (served !== undefined) service.server.routes.set(read, served)
    button('Try again', system(m)).click()
    await until(() => expect(fact(m, 'data-root')).toBe('C:\\ProgramData\\Tetera'))
    expect(system(m).querySelector('.notice')).toBeNull()
  })

  it('shows the newest read, whatever order the answers come in', async () => {
    const service = new SettingsService()
    const waiting = heldReads(service)
    // The first read fails; the next two are asked, and answered newest first.
    service.server.routes.set('GET /api/v1/system/port', () => json({ detail: 'No.' }, 500))
    const m = await open(service)
    await until(() => expect(system(m).querySelector('.notice')).not.toBeNull())
    service.server.routes.set('GET /api/v1/system/port', () => json(5000))
    button('Try again', system(m)).click()
    await until(() => expect(waiting).toHaveLength(2))
    button('Try again', system(m)).click()
    await until(() => expect(waiting).toHaveLength(3))
    waiting[0]?.('C:\\First')
    waiting[2]?.('D:\\Newest')
    await until(() => expect(fact(m, 'data-root')).toBe('D:\\Newest'))
    waiting[1]?.('C:\\Older')
    await vi.advanceTimersByTimeAsync(0)
    expect(fact(m, 'data-root')).toBe('D:\\Newest')
  })

  it('reads them again once the connection is back', async () => {
    const service = new SettingsService()
    const m = await open(service)
    await until(() => expect(fact(m, 'port')).toBe('5000'))
    const connection = useConnectionStore(m.pinia)
    service.server.kill()
    await timeUntil(() => connection.state === 'reconnecting', 10_000)
    Object.assign(service.values.system ?? {}, { data_root: 'E:\\Tetera', port: 5002 })
    service.server.revive()
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY)
    await until(() => expect(fact(m, 'port')).toBe('5002'))
    expect(fact(m, 'data-root')).toBe('E:\\Tetera')
  })

  it('says a service that doesn’t say where it keeps its data', async () => {
    const parts: SettingsParts = { system: false }
    const m = await open(new SettingsService(parts))
    await until(() =>
      expect(system(m).textContent?.trim()).toBe(
        'The service doesn’t say where it keeps its data.',
      ),
    )
  })
})
