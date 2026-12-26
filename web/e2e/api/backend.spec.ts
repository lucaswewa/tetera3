// What a test's service computes on (service.ts): the CPU, as the server's own tests do (CLAUDE.md,
// "Tests"), unless the test run asks for the GPU with TETERA_CUDA=1, or is Checkpoint A's baseline
// or soak, which measure the machine as it is. So no test's start goes through NVIDIA's driver
// and NVRTC without asking: they end a server that starts as memory runs short (P1.10's notes).
// And in every run, the host unread and every power action a dry run (P2.16).
import { API_PREFIX, expect, gpuAsked, measuring, serverEnvironment, test } from './service.js'

/** Why the server computes on the CPU when TETERA_FORCE_CPU asks (tetera-compute's `select`). */
const FORCED = 'the CPU, as TETERA_FORCE_CPU asks'

/** The variables the server's environment depends on. */
const VARIABLES = [
  'TETERA_CUDA',
  'TETERA_BASELINE',
  'TETERA_SOAK',
  'TETERA_FORCE_CPU',
  'TETERA_HOST_HEALTH',
] as const

type Variables = Partial<Record<(typeof VARIABLES)[number], string>>

/** The environment the server is given in a run with `variables` alone set. */
function environmentWith(variables: Variables): NodeJS.ProcessEnv {
  const before = VARIABLES.map((name) => [name, process.env[name]] as const)
  const put = (name: string, value: string | undefined) => {
    if (value === undefined) delete process.env[name]
    else process.env[name] = value
  }
  for (const name of VARIABLES) put(name, variables[name])
  try {
    return serverEnvironment()
  } finally {
    for (const [name, value] of before) put(name, value)
  }
}

/** The TETERA_FORCE_CPU the server is given in a run with `variables` alone set. */
function forcedWith(variables: Variables): string | undefined {
  return environmentWith(variables).TETERA_FORCE_CPU
}

test('the service computes on the CPU, unless TETERA_CUDA=1 asks for the GPU', async ({
  service,
}) => {
  test.skip(measuring() && !gpuAsked(), 'a run that measures the machine keeps its backend')
  const answer = await fetch(`${service.url}${API_PREFIX}/system/properties`)
  expect(answer.ok).toBe(true)
  const { backend } = (await answer.json()) as { backend: { name: string; why: string } }
  if (gpuAsked()) expect(backend.name).toBe('cuda')
  else expect(backend).toEqual({ name: 'cpu', why: FORCED })
})

test('the server is given TETERA_FORCE_CPU=1, unless the run asks for the GPU or measures the machine', () => {
  expect(forcedWith({})).toBe('1')
  // TETERA_CUDA, read as the server reads a switch: 1, true, yes or on, in any case.
  for (const value of ['1', 'true', 'TRUE', ' yes ', 'On']) {
    expect(forcedWith({ TETERA_CUDA: value }), JSON.stringify(value)).toBeUndefined()
  }
  for (const value of ['', '0', 'false', 'no', 'off', 'cuda']) {
    expect(forcedWith({ TETERA_CUDA: value }), JSON.stringify(value)).toBe('1')
  }
  // Checkpoint A's baseline and soak, each variable read as its test reads it: exactly 1.
  expect(forcedWith({ TETERA_BASELINE: '1' })).toBeUndefined()
  expect(forcedWith({ TETERA_SOAK: '1' })).toBeUndefined()
  expect(forcedWith({ TETERA_BASELINE: 'true' })).toBe('1')
  expect(forcedWith({ TETERA_SOAK: '0' })).toBe('1')
  // Where nothing is forced, the run's own environment is the server's.
  expect(forcedWith({ TETERA_CUDA: '1', TETERA_FORCE_CPU: 'yes' })).toBe('yes')
})

test('the service leaves the host unread, and makes every power action a dry run', async ({
  service,
}) => {
  const status = await fetch(`${service.url}${API_PREFIX}/status/status`)
  expect(status.ok).toBe(true)
  const said = (await status.json()) as { host?: unknown[]; host_unread?: string }
  expect(said.host).toBeUndefined()
  expect(said.host_unread).toContain('TETERA_HOST_HEALTH')
  const power = await fetch(`${service.url}${API_PREFIX}/power/actions`)
  expect(power.ok).toBe(true)
  const actions = (await power.json()) as { dry_run: boolean }
  expect(actions.dry_run).toBe(true)
})

test('the server is given TETERA_HOST_HEALTH=0 in every run, the GPU’s and the measuring ones too', () => {
  const runs: Variables[] = [
    {},
    { TETERA_CUDA: '1' },
    { TETERA_BASELINE: '1' },
    { TETERA_SOAK: '1' },
    { TETERA_HOST_HEALTH: '1' },
  ]
  for (const run of runs) {
    expect(environmentWith(run).TETERA_HOST_HEALTH, JSON.stringify(run)).toBe('0')
  }
})
