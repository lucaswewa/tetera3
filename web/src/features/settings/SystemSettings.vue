<script setup lang="ts">
// Settings, System (P1.28): where the server keeps its data and the port it listens on, read only,
// from P1.18's `system` Thing, its `data_root` and `port`. Both are its configuration's, read as
// it starts, so they are read as the section opens, and again once the connection is back.
import { computed, ref, watch } from 'vue'
import { messageOf, useConnectionStore, useThing } from '../../api'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'

/** What the section shows, once it is read. */
interface Facts {
  readonly dataRoot: string
  readonly port: number | null
}

const connection = useConnectionStore()
const system = useThing('system')

const facts = ref<Facts>()
const unread = ref<string>()

/** Each read, counted: the newest wins, whatever order the answers come in. */
let asked = 0
async function read(): Promise<void> {
  const thing = system.value
  if (thing === undefined) return
  const mine = ++asked
  try {
    const [dataRoot, port] = await Promise.all([thing.read('data_root'), thing.read('port')])
    if (mine !== asked) return
    facts.value = { dataRoot, port }
    unread.value = undefined
  } catch (error) {
    if (mine === asked) unread.value = messageOf(error)
  }
}

// Read as it opens, and again each time the service describes it again, as after a restart.
watch(
  () => (connection.state === 'connected' ? connection.descriptions?.system : undefined),
  (td) => {
    if (td !== undefined) void read()
  },
  { immediate: true },
)

const shown = computed(() => {
  if (connection.descriptions === undefined) return 'reading'
  if (connection.descriptions.system === undefined) return 'missing'
  if (facts.value !== undefined) return 'facts'
  return unread.value === undefined ? 'reading' : 'unread'
})
</script>

<template>
  <div class="system">
    <p v-if="shown === 'missing'" class="said">The service doesn’t say where it keeps its data.</p>
    <p v-else-if="shown === 'reading'" class="said" role="status">Reading the system…</p>
    <Notice v-else-if="shown === 'unread'" tone="danger" title="Couldn’t read the system">
      <p>{{ unread }}</p>
      <Button class="again" label="Try again" @click="read" />
    </Notice>
    <template v-else-if="facts !== undefined">
      <dl class="facts">
        <div>
          <dt>Data root</dt>
          <dd class="data-root">{{ facts.dataRoot }}</dd>
        </div>
        <div>
          <dt>Port</dt>
          <dd class="port">{{ facts.port ?? 'Not said yet' }}</dd>
        </div>
      </dl>
      <p class="hint">
        The folder the server keeps its datasets, settings and log in, and the port it listens on,
        on this PC alone. Both are its configuration file’s, read as it starts: change them there,
        and start it again.
      </p>
    </template>
  </div>
</template>

<style scoped>
.system {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.said {
  color: var(--text-muted);
}

.facts {
  display: grid;
  gap: var(--space-2);
}

.facts > div {
  display: grid;
  grid-template-columns: 8rem minmax(0, 1fr);
  gap: var(--space-4);
  align-items: baseline;
}

.facts dt {
  color: var(--text-muted);
}

.facts dd {
  overflow-wrap: anywhere;
  font-variant-numeric: tabular-nums;
}

.hint {
  max-inline-size: 40rem;
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.again {
  margin-block-start: var(--space-2);
}
</style>
