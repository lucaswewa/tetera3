// The service with the sample extensions (P1.29) for a test that asks for them, and the plain
// one for every other: `tetera-server-samples` and `tetera-server` (P1.00's notes). A test asks
// with `serviceSamples`, and the service it starts again is the one it asked for.
import { API_PREFIX, expect, test, type Service } from './service.js'

/** The simulated instrument, as `configs/simulated.toml` has it. */
const SIMULATED = { stage: 'sim-stage', camera: 'sim-camera' } as const

/** The sample extension whose workflow is a Thing, `spiral_scan` (P1.29). */
const SPIRAL_SCAN = 'org.tetera.samples.spiral-scan'

/** What `service` has installed, by ID, and the Things it serves, by name: asked straight. */
async function served(service: Service): Promise<{ installed: string[]; things: string[] }> {
  const read = async (path: string): Promise<unknown> => {
    const answer = await fetch(`${service.url}${API_PREFIX}/${path}`)
    expect(answer.status, path).toBe(200)
    return answer.json()
  }
  const installed = ((await read('extensions/extensions')) as { id: string }[]).map((e) => e.id)
  const things = Object.keys((await read('things/')) as Record<string, unknown>)
  return { installed, things }
}

test.describe('a test that asks for the samples', () => {
  test.use({ serviceDevices: SIMULATED, serviceSamples: true })

  test('has a service with them, their workflow a Thing, and again once it starts again', async ({
    service,
  }) => {
    const first = await served(service)
    expect(first.installed).toContain(SPIRAL_SCAN)
    expect(first.things).toContain('spiral_scan')

    await service.stop()
    await service.restart()
    const again = await served(service)
    expect(again.installed).toContain(SPIRAL_SCAN)
    expect(again.things).toContain('spiral_scan')
  })
})

test.describe('a test that doesn’t ask', () => {
  test.use({ serviceDevices: SIMULATED })

  test('has the plain service, without them', async ({ service }) => {
    const plain = await served(service)
    expect(plain.installed).toContain('tetera.wf-capture')
    expect(plain.installed).not.toContain(SPIRAL_SCAN)
    expect(plain.things).not.toContain('spiral_scan')
  })
})
