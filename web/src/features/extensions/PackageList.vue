<script setup lang="ts">
// The packages installed (P2.17), after Tetera's `ExtensionsSection.vue`: each by its name, its
// version, who made it, its licence and kind, and what it provides and asks for; what this start
// did with it, and, when the next start will differ, what that will do, with the guard that
// refused it and why. Each is disabled, enabled or removed, every change waiting for the next
// start; a removal is withdrawn by Keep until then. None of the `extensions` Thing's properties
// is observed, so they are read every 5 s, and at once after a change. One change at a time; a
// refusal shows by its package, in the server's words.
import { computed, ref, shallowRef, watch } from 'vue'
import { messageOf, useProperty, useThing, useThingsStore } from '../../api'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import {
  ACTIONS,
  CHANGE_LABELS,
  EVERY,
  EXTENSIONS,
  PERMISSIONS,
  PROVIDES,
  bySaid,
  rowsOf,
  startSaid,
  type Change,
  type Installed,
  type Manifest,
  type Pending,
  type Planned,
  type Provides,
  type Row,
} from './extensions'

const things = useThingsStore()
const extensions = useThing(EXTENSIONS)
const installedRead = useProperty(EXTENSIONS, 'installed', EVERY)
const planRead = useProperty(EXTENSIONS, 'plan', EVERY)
const pendingRead = useProperty(EXTENSIONS, 'pending', EVERY)

/** A property's value, once it is read. */
function known<T>(read: typeof installedRead): T | undefined {
  const state = read.state.value
  return state?.known === true ? (state.value as T) : undefined
}

const installed = computed(() => known<Installed[]>(installedRead))
const plan = computed(() => known<Planned[]>(planRead))
const pending = computed(() => known<Pending[]>(pendingRead))

/** Why the packages couldn't be read, the last time they were, while none is known. */
const unread = computed(
  () =>
    installedRead.state.value?.unread ??
    planRead.state.value?.unread ??
    pendingRead.state.value?.unread,
)

/**
 * What each package's manifest said, the last time it was read: the server reads none for one
 * whose removal is asked, which keeps its name meanwhile.
 */
const manifests = shallowRef<ReadonlyMap<string, Manifest>>(new Map())
watch(installed, (now) => {
  const seen = new Map(manifests.value)
  for (const one of now ?? []) if (one.manifest) seen.set(one.id, one.manifest)
  manifests.value = seen
})

const rows = computed(() => {
  if (installed.value === undefined || plan.value === undefined || pending.value === undefined) {
    return undefined
  }
  return rowsOf(installed.value, plan.value, pending.value, manifests.value)
})

/** Each kind of thing provided, by its name. */
const PROVIDED: Readonly<Record<Provides, string>> = Object.fromEntries(PROVIDES) as Record<
  Provides,
  string
>

/** The package a change is asked of, while it is. */
const asking = ref<string>()
/** The last change's refusal: its package, and the server's words. */
const refused = ref<{ readonly id: string; readonly words: string }>()

/** Reads the packages again, every property followed, as after a change. */
async function readAgain(): Promise<void> {
  await things.thing(EXTENSIONS)?.read()
}

/** Asks for `change` of `row`, then reads the packages again. */
async function ask(row: Row, change: Change): Promise<void> {
  const thing = extensions.value
  if (thing === undefined || asking.value !== undefined) return
  asking.value = row.id
  refused.value = undefined
  try {
    await thing.run(ACTIONS[change], { id: row.id })
  } catch (error) {
    refused.value = { id: row.id, words: messageOf(error) }
  } finally {
    asking.value = undefined
  }
  await readAgain()
}

/** What `row` asks the host for, in words. */
const asksFor = (row: Row) => row.permissions.map((one) => PERMISSIONS[one]).join(', ')
</script>

<template>
  <section class="part" aria-labelledby="extensions-installed">
    <h3 id="extensions-installed" class="part-title">Installed</h3>
    <Notice
      v-if="rows === undefined && unread !== undefined"
      tone="danger"
      title="Couldn’t read the packages"
    >
      <p>{{ unread }}</p>
      <Button class="again" label="Try again" @click="readAgain" />
    </Notice>
    <p v-else-if="rows === undefined" class="said" role="status">Reading the packages…</p>
    <p v-else-if="rows.length === 0" class="said">No package is installed.</p>
    <ul v-else class="rows">
      <li
        v-for="row in rows"
        :key="row.id"
        class="row"
        :data-extension="row.id"
        :data-waits="row.waits || undefined"
      >
        <div class="title">
          <h4 class="name">{{ row.name }}</h4>
          <span v-if="row.version !== ''" class="version">{{ row.version }}</span>
          <span v-if="row.waits" class="waits">Waits for a restart</span>
        </div>
        <p v-if="bySaid(row) !== ''" class="by">{{ bySaid(row) }}</p>
        <p v-if="row.description !== undefined" class="description">{{ row.description }}</p>
        <dl class="facts">
          <div v-if="row.name !== row.id" data-fact="id">
            <dt>ID</dt>
            <dd>{{ row.id }}</dd>
          </div>
          <div v-for="one in row.provides" :key="one.kind" :data-provides="one.kind">
            <dt>{{ PROVIDED[one.kind] }}</dt>
            <dd>{{ one.names.join(', ') }}</dd>
          </div>
          <div v-if="row.permissions.length > 0" data-fact="permissions">
            <dt>Asks for</dt>
            <dd>{{ asksFor(row) }}</dd>
          </div>
          <div data-start="now">
            <dt>This start</dt>
            <dd>{{ startSaid(row.now, row, 'now') }}</dd>
          </div>
          <div v-if="row.waits" data-start="next">
            <dt>The next start</dt>
            <dd>{{ startSaid(row.next, row, 'next') }}</dd>
          </div>
        </dl>
        <div class="buttons">
          <Button
            v-for="change in row.changes"
            :key="change"
            :kind="change === 'remove' ? 'danger' : 'outlined'"
            :label="CHANGE_LABELS[change]"
            :aria-label="`${CHANGE_LABELS[change]} ${row.name}`"
            :disabled="asking !== undefined"
            :data-change="change"
            @click="ask(row, change)"
          />
        </div>
        <p v-if="refused?.id === row.id" class="error" role="alert">Refused: {{ refused.words }}</p>
      </li>
    </ul>
  </section>
</template>

<style scoped>
.part {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.said {
  color: var(--text-muted);
}

.rows {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  margin: 0;
  padding: 0;
  list-style: none;
}

.row {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  padding: var(--space-4);
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-control);
  background: var(--surface-raised);
}

.row[data-waits] {
  border-color: var(--warning);
}

.title {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2) var(--space-3);
  align-items: baseline;
}

.name {
  font-size: var(--font-size-body);
  font-weight: var(--weight-semibold);
}

.version,
.by {
  color: var(--text-muted);
}

.waits {
  color: var(--warning);
  font-weight: var(--weight-semibold);
}

.description {
  max-inline-size: 40rem;
}

.facts {
  display: grid;
  gap: var(--space-1);
}

.facts div {
  display: grid;
  grid-template-columns: 9rem minmax(0, 1fr);
  gap: var(--space-2);
}

.facts dt {
  color: var(--text-muted);
}

.facts dd {
  overflow-wrap: anywhere;
}

.buttons {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}

.error {
  color: var(--danger);
  font-size: var(--font-size-small);
}

.again {
  margin-block-start: var(--space-2);
}
</style>
