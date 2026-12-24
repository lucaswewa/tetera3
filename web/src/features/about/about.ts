// What the About tab makes of what the server says (P1.21), after microscope's
// `web/src/system/AboutPage.vue` and Tetera's `web/src/features/about/about.ts`: P1.18's `system`
// Thing's properties read as one, and checked; Windows, the compute backend and its reason, and
// how long the server has run, in words; which extension provided each device; and where the
// source and its issues are. Pure, so they are tested without a page.
import type { ValueOf } from '../../api'

/** What the `system` Thing says of the machine and the server, all at once. */
export interface SystemFacts {
  readonly hostname: ValueOf<'system', 'hostname'>
  readonly version: ValueOf<'system', 'version'>
  readonly extension_api: ValueOf<'system', 'extension_api'>
  readonly windows: ValueOf<'system', 'windows'>
  readonly gpus: ValueOf<'system', 'gpus'>
  readonly backend: ValueOf<'system', 'backend'>
  readonly data_root: ValueOf<'system', 'data_root'>
  readonly port: ValueOf<'system', 'port'>
  readonly started: ValueOf<'system', 'started'>
  readonly uptime: ValueOf<'system', 'uptime'>
}

/** The extensions the server installed, and what each registered. */
export type Extensions = ValueOf<'extensions', 'extensions'>
export type Registered = ValueOf<'extensions', 'registered'>

/** Where the source is kept. */
export const REPOSITORY = 'https://github.com/lucaswewa/tetera3'

/** Where a problem is reported. */
export const ISSUES = `${REPOSITORY}/issues`

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

/**
 * `value`, the `system` Thing's properties as one read gives them, as facts: undefined unless
 * each the tab shows is of its shape.
 */
export function readFacts(value: unknown): SystemFacts | undefined {
  if (!isRecord(value)) return undefined
  const strings = ['hostname', 'version', 'extension_api', 'data_root', 'started'] as const
  if (!strings.every((key) => typeof value[key] === 'string')) return undefined
  if (typeof value.uptime !== 'number') return undefined
  if (value.port !== null && typeof value.port !== 'number') return undefined
  const { windows, gpus, backend } = value
  if (windows !== null && !(isRecord(windows) && typeof windows.name === 'string')) {
    return undefined
  }
  if (!Array.isArray(gpus) || !gpus.every((gpu) => isRecord(gpu) && typeof gpu.name === 'string')) {
    return undefined
  }
  if (!isRecord(backend) || typeof backend.name !== 'string' || typeof backend.why !== 'string') {
    return undefined
  }
  return value as unknown as SystemFacts
}

/** Windows as people name it: its edition, its release and its build. */
export function windowsSaid(windows: SystemFacts['windows']): string {
  if (windows === null) return 'Not known'
  const release = windows.release == null || windows.release === '' ? '' : ` ${windows.release}`
  return `${windows.name}${release}, build ${windows.build}`
}

/** The backend's name, for people. */
export function backendSaid(name: string): string {
  if (name === 'cuda') return 'CUDA, on the graphics card'
  if (name === 'cpu') return 'The processor (CPU)'
  return name
}

/** `text` as a sentence: its first letter a capital, and a full stop at its end. */
export function sentence(text: string): string {
  const trimmed = text.trim()
  if (trimmed === '') return trimmed
  const first = trimmed.charAt(0).toUpperCase() + trimmed.slice(1)
  return /[.!?…]$/.test(first) ? first : `${first}.`
}

/** A span of time, `ms` long, for people: its two largest units, from seconds to days. */
export function durationSaid(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000))
  const parts: [number, string][] = [
    [Math.floor(seconds / 86_400), 'd'],
    [Math.floor((seconds % 86_400) / 3_600), 'h'],
    [Math.floor((seconds % 3_600) / 60), 'min'],
    [seconds % 60, 's'],
  ]
  const first = parts.findIndex(([value]) => value > 0)
  if (first === -1) return '0 s'
  return parts
    .slice(first, first + 2)
    .filter(([value]) => value > 0)
    .map(([value, unit]) => `${value} ${unit}`)
    .join(' ')
}

/** The extension that provided each kind of device, as people name it, by the kind. */
export function providers(
  registered: Registered,
  extensions: Extensions,
): ReadonlyMap<string, string> {
  const named = new Map(extensions.map((one) => [one.id, `${one.name} ${one.version}`]))
  return new Map(
    registered
      .filter((one) => one.what === 'device')
      .map((one) => [one.id, named.get(one.by) ?? one.by]),
  )
}
