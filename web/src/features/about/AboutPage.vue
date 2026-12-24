<script setup lang="ts">
// The About tab (P1.21), after microscope's `web/src/system/AboutPage.vue` and Tetera's
// `web/src/features/about/AboutTab.vue`: the microscope's computer, its Windows, Tetera's version
// and how long the server has run, where it keeps its data and the port it listens on; each
// device, of what kind, from which extension, and how it is; the graphics cards, and what the
// server computes on and why; what the software is for; and where its source, its issues and the
// service's API are. P1.18's `system` and `extensions` Things are read as the tab opens, and again
// once the connection is back; the devices come from the status, as the indicator has it.
import { computed, onScopeDispose, ref, shallowRef, useId, watch } from 'vue'
import { messageOf, useConnectionStore, useThing } from '../../api'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import { sizeOf } from '../logging'
import { LOOKS, LevelIcon, ROLES, clockTime, useInstrumentStatus, type Role } from '../status'
import {
  ISSUES,
  REPOSITORY,
  backendSaid,
  durationSaid,
  providers,
  readFacts,
  sentence,
  windowsSaid,
  type Extensions,
  type Registered,
  type SystemFacts,
} from './about'

const connection = useConnectionStore()
const system = useThing('system')
const extensionsThing = useThing('extensions')
const status = useInstrumentStatus()
const id = useId()

/** What a fact is shown as until it is read. */
const UNREAD = '…'

const facts = shallowRef<SystemFacts>()
const unread = ref<string>()
/** When the facts were read, for the uptime counted on from them. */
const readAt = ref<number>()
const installed = shallowRef<{ extensions: Extensions; registered: Registered }>()

let gone = false
/** Each read, counted: the newest wins, whatever order the answers come in. */
let asked = 0
async function read(): Promise<void> {
  const thing = system.value
  const others = extensionsThing.value
  const mine = ++asked
  const stale = () => gone || mine !== asked
  await Promise.all([
    (async () => {
      if (thing === undefined) return
      try {
        const value = readFacts(await thing.thing.readAllProperties())
        if (stale()) return
        if (value === undefined) {
          unread.value = 'the service said something that isn’t about its computer'
          return
        }
        facts.value = value
        readAt.value = performance.now()
        unread.value = undefined
      } catch (error) {
        if (!stale()) unread.value = messageOf(error)
      }
    })(),
    (async () => {
      if (others === undefined) return
      try {
        const all = await others.thing.readAllProperties()
        const { extensions, registered } = all
        if (!stale() && Array.isArray(extensions) && Array.isArray(registered)) {
          installed.value = {
            extensions: extensions as Extensions,
            registered: registered as Registered,
          }
        }
      } catch {
        // Without them, a device's extension isn't said.
      }
    })(),
  ])
}

// Read as the tab opens, and again once the connection is back: the server may have begun again.
watch(
  () => connection.state === 'connected' && system.value !== undefined,
  (ready) => {
    if (ready) void read()
  },
  { immediate: true },
)

// The uptime, counted on between its readings.
const now = ref(performance.now())
const ticking = setInterval(() => (now.value = performance.now()), 1_000)
onScopeDispose(() => {
  gone = true
  clearInterval(ticking)
})
const uptime = computed(() => {
  const known = facts.value
  const at = readAt.value
  if (known === undefined || at === undefined) return undefined
  return durationSaid(known.uptime + Math.max(0, now.value - at))
})

/** The facts of the computer and the server, in order. */
const about = computed(() => {
  const known = facts.value
  const running =
    known === undefined
      ? UNREAD
      : `Since ${clockTime(known.started)}${uptime.value === undefined ? '' : `, for ${uptime.value}`}`
  return [
    { key: 'hostname', label: 'Computer', value: known?.hostname ?? UNREAD },
    { key: 'windows', label: 'Windows', value: known ? windowsSaid(known.windows) : UNREAD },
    { key: 'version', label: 'Tetera', value: known ? `Version ${known.version}` : UNREAD },
    {
      key: 'extension-api',
      label: 'Extension API',
      value: known ? `Version ${known.extension_api}` : UNREAD,
    },
    { key: 'running', label: 'Running', value: running },
    { key: 'data-root', label: 'Data folder', value: known?.data_root ?? UNREAD },
    {
      key: 'port',
      label: 'Port',
      value: known === undefined ? UNREAD : (known.port?.toString() ?? 'Not listening yet'),
    },
  ]
})

const ORDER: readonly Role[] = ['stage', 'objective', 'illumination', 'camera']
const madeBy = computed(() =>
  installed.value === undefined
    ? new Map<string, string>()
    : providers(installed.value.registered, installed.value.extensions),
)
/** Each role: the device in it, of what kind, from which extension, as the status says. */
const hardware = computed(() =>
  ORDER.map((role) => {
    const device = status.status?.devices.find((one) => one.role === role)
    const kind = device?.kind ?? undefined
    return {
      role,
      name: ROLES[role],
      device,
      kind: kind ?? (device === undefined ? undefined : 'A device the configuration doesn’t name'),
      from: kind === undefined ? undefined : madeBy.value.get(kind),
    }
  }),
)

const docs = computed(() => new URL('/docs', connection.client.root).href)
const gpuSaid = (gpu: SystemFacts['gpus'][number]) =>
  [
    gpu.vendor ?? undefined,
    gpu.driver == null ? undefined : `driver ${gpu.driver}`,
    gpu.memory_bytes > 0 ? `${sizeOf(gpu.memory_bytes)} of memory` : undefined,
  ]
    .filter((part) => part !== undefined)
    .join(', ')
</script>

<template>
  <section class="about" :aria-labelledby="id">
    <h1 :id="id" class="title">About</h1>
    <Notice
      v-if="connection.state === 'connected' && system === undefined"
      tone="warning"
      title="The service doesn’t say what it runs on"
    >
      Its computer and its software can’t be shown until it does.
    </Notice>
    <Notice
      v-else-if="unread !== undefined"
      tone="danger"
      title="What the service runs on couldn’t be read"
    >
      <p>{{ unread }}</p>
      <Button label="Try again" @click="read()" />
    </Notice>

    <section class="part" :aria-labelledby="`${id}-computer`" data-part="computer">
      <h2 :id="`${id}-computer`" class="heading">This microscope</h2>
      <dl class="facts">
        <div v-for="fact in about" :key="fact.key" :data-fact="fact.key">
          <dt>{{ fact.label }}</dt>
          <dd>{{ fact.value }}</dd>
        </div>
      </dl>
    </section>

    <section class="part" :aria-labelledby="`${id}-hardware`" data-part="hardware">
      <h2 :id="`${id}-hardware`" class="heading">Hardware</h2>
      <dl class="facts">
        <div v-for="row in hardware" :key="row.role" :data-role="row.role">
          <dt>{{ row.name }}</dt>
          <dd v-if="row.device === undefined" class="none">
            {{ status.status === undefined ? UNREAD : 'None configured' }}
          </dd>
          <dd v-else class="device">
            <span class="kind">{{ row.kind }}</span>{{
              row.from === undefined ? '' : `, from ${row.from}`
            }}{{ ': '
            }}<span class="level" :data-level="row.device.level"
              ><LevelIcon :level="row.device.level" />{{ LOOKS[row.device.level].word }}</span
            >
          </dd>
        </div>
      </dl>
    </section>

    <section class="part" :aria-labelledby="`${id}-compute`" data-part="compute">
      <h2 :id="`${id}-compute`" class="heading">Graphics and computing</h2>
      <dl class="facts">
        <div data-fact="gpus">
          <dt>Graphics cards</dt>
          <dd v-if="facts === undefined">{{ UNREAD }}</dd>
          <dd v-else-if="facts.gpus.length === 0">None found</dd>
          <dd v-else>
            <ul class="gpus">
              <li v-for="(gpu, i) in facts.gpus" :key="`${gpu.name}-${i}`">
                <strong>{{ gpu.name }}</strong>
                <span v-if="gpuSaid(gpu) !== ''" class="gpu-said">{{ gpuSaid(gpu) }}</span>
              </li>
            </ul>
          </dd>
        </div>
        <div data-fact="backend" :data-backend="facts?.backend.name">
          <dt>Computes on</dt>
          <dd>{{ facts === undefined ? UNREAD : backendSaid(facts.backend.name) }}</dd>
        </div>
        <div data-fact="why">
          <dt>Why</dt>
          <dd>{{ facts === undefined ? UNREAD : sentence(facts.backend.why) }}</dd>
        </div>
      </dl>
    </section>

    <section class="part" :aria-labelledby="`${id}-use`" data-part="use">
      <h2 :id="`${id}-use`" class="heading">What it is for</h2>
      <p>
        Tetera runs a microscope for research and for teaching. It is not a medical device: don’t
        rely on it to find, treat or rule out an illness, or to decide anything about a person’s
        health or care.
      </p>
      <p>
        It comes with no warranty. It is free software under the MIT licence: what it is made from
        and how is in its source.
      </p>
    </section>

    <section class="part" :aria-labelledby="`${id}-links`" data-part="links">
      <h2 :id="`${id}-links`" class="heading">Links</h2>
      <ul class="links">
        <li>
          <a :href="REPOSITORY" target="_blank" rel="noreferrer"
            >The source code<span class="visually-hidden"> (opens in a new tab)</span></a
          >
        </li>
        <li>
          <a :href="ISSUES" target="_blank" rel="noreferrer"
            >Report a problem<span class="visually-hidden"> (opens in a new tab)</span></a
          >
        </li>
        <li>
          <a :href="docs" target="_blank" rel="noreferrer"
            >The service’s API<span class="visually-hidden"> (opens in a new tab)</span></a
          >
        </li>
      </ul>
    </section>
  </section>
</template>

<style scoped>
.about {
  display: flex;
  flex-direction: column;
  gap: var(--space-6);
  max-inline-size: 52rem;
  padding: var(--space-6);
}

.title {
  margin: 0;
  font-size: var(--font-size-page);
  font-weight: var(--weight-semibold);
}

.part {
  display: grid;
  gap: var(--space-3);
}

.heading {
  margin: 0;
  font-size: var(--font-size-title);
  font-weight: var(--weight-semibold);
}

.part p {
  margin: 0;
  max-inline-size: 40rem;
}

.facts {
  display: grid;
  gap: var(--space-2);
  margin: 0;
}

.facts > div {
  display: grid;
  grid-template-columns: 11rem minmax(0, 1fr);
  gap: var(--space-4);
  align-items: baseline;
}

.facts dt,
.none,
.gpu-said {
  color: var(--text-muted);
}

.facts dd {
  margin: 0;
  overflow-wrap: anywhere;
}

.kind {
  font-weight: var(--weight-semibold);
}

.level {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  vertical-align: bottom;
}

.gpus {
  display: grid;
  gap: var(--space-1);
  margin: 0;
  padding: 0;
  list-style: none;
}

.gpus li {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-1) var(--space-3);
}

.links {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2) var(--space-6);
  margin: 0;
  padding: 0;
  list-style: none;
}

.links a {
  color: var(--accent-text);
}

@media (max-width: 40rem) {
  .facts > div {
    grid-template-columns: minmax(0, 1fr);
    gap: 0;
  }
}
</style>
