<script setup lang="ts">
// What waits for the next start, and the service's restart (P2.17), after Tetera's
// `RestartBanner.vue`: each package whose next start differs, in the server's words, from the
// `extensions` Thing's `restart_needed`, read with the packages every 5 s; then the restart, as
// the `power` Thing offers it (`restart.ts`). Where power says it can't be asked for here, as on a
// server run in a console, it says why, in power's words. Where it can, "Restart the service…"
// asks first, in a dialog that says what it does and the commands it runs, and whether power's
// dry run is on; confirmed, it is requested and confirmed. Then the section says the restart is
// under way, until the connection is back; or, for a dry run, that nothing was restarted. A
// refusal, as while a hardware job runs, is said in the dialog, in power's words. Beside the
// offer, a link goes to P2.18's Power tab, at the shell's route, which can also force a restart
// past a hardware job: this restart never does.
import { computed, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'
import { messageOf, useConnectionStore, useProperty, useThing } from '../../api'
import Button from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'
import Notice from '../../ui/Notice.vue'
import { EVERY, EXTENSIONS, type RestartReason } from './extensions'
import { POWER, offerOf, restartService, type PowerActions, type Restarted } from './restart'

const connection = useConnectionStore()
const reasonsRead = useProperty(EXTENSIONS, 'restart_needed', EVERY)
const power = useThing(POWER)

/** Why the next start differs, for each package, once it is read. */
const reasons = computed(() => {
  const state = reasonsRead.state.value
  return state?.known === true ? (state.value as RestartReason[]) : []
})

/** Power's actions, once read. */
const actions = ref<PowerActions>()
/** Why they couldn't be read, the last time they were. */
const actionsUnread = ref<string>()

/** Each read, counted: the newest wins, whatever order the answers come in. */
let asked = 0
async function readActions(): Promise<void> {
  const thing = power.value
  if (thing === undefined) return
  const mine = ++asked
  try {
    const read = await thing.read('actions')
    if (mine !== asked) return
    actions.value = read
    actionsUnread.value = undefined
  } catch (error) {
    if (mine === asked) actionsUnread.value = messageOf(error)
  }
}

// Read as it opens, and again each time the service describes power again, as after a restart.
watch(
  () => (connection.state === 'connected' ? connection.descriptions?.[POWER] : undefined),
  (td) => {
    if (td !== undefined) void readActions()
  },
  { immediate: true },
)

const offer = computed(() => offerOf(actions.value))

const open = ref(false)
const restarting = ref(false)
const restarted = ref<Restarted>()
const refused = ref<string>()

// Once the connection is back after a restart, the restart is done: nothing more to say.
watch(
  () => connection.state,
  (now, before) => {
    if (now === 'connected' && before !== 'connected' && restarted.value?.kind === 'restarting') {
      restarted.value = undefined
    }
  },
)

function ask(): void {
  refused.value = undefined
  open.value = true
}

async function restart(): Promise<void> {
  const thing = power.value
  if (thing === undefined || restarting.value) return
  restarting.value = true
  refused.value = undefined
  try {
    restarted.value = await restartService(thing)
    open.value = false
  } catch (error) {
    refused.value = messageOf(error)
  } finally {
    restarting.value = false
  }
}
</script>

<template>
  <div v-if="reasons.length > 0 || restarted !== undefined" class="restart">
    <Notice v-if="reasons.length > 0" tone="warning" title="Waiting for a restart">
      <ul class="reasons">
        <li v-for="reason in reasons" :key="reason.extension" :data-reason="reason.extension">
          {{ reason.why }}
        </li>
      </ul>
      <p v-if="connection.descriptions?.[POWER] === undefined" class="offer">
        Restart the service where it runs, and they take effect.
      </p>
      <p v-else-if="offer === undefined && actionsUnread !== undefined" class="offer">
        Whether the service can be restarted from here couldn’t be read: {{ actionsUnread }}
      </p>
      <p v-else-if="offer !== undefined && !offer.can" class="offer" data-unavailable>
        The service can’t be restarted from here: {{ offer.why }}.
      </p>
      <div v-else-if="offer !== undefined && offer.can" class="offer">
        <Button label="Restart the service…" :disabled="restarting" @click="ask" />
        <p class="elsewhere">
          Or restart it from the <RouterLink :to="{ name: 'power' }">Power tab</RouterLink>, which
          can force it past a hardware job.
        </p>
      </div>
    </Notice>
    <div class="said-live" aria-live="polite">
      <Notice v-if="restarted?.kind === 'restarting'" tone="info" title="Restarting">
        <p>The service is restarting. The app connects again once it is back.</p>
      </Notice>
      <Notice v-else-if="restarted?.kind === 'dry-run'" tone="info" title="A dry run">
        <p>Power’s dry run is on, so nothing was restarted. It would have run:</p>
        <pre class="commands"><code>{{ restarted.commands.join('\n') }}</code></pre>
      </Notice>
    </div>
    <Dialog
      v-if="offer !== undefined && offer.can"
      v-model:open="open"
      title="Restart the service?"
      :description="`${offer.what}.`"
    >
      <p v-if="offer.dryRun">Power’s dry run is on: nothing is restarted, and it is logged.</p>
      <p>It runs:</p>
      <pre class="commands"><code>{{ offer.commands.join('\n') }}</code></pre>
      <p v-if="refused !== undefined" class="error" role="alert">
        It wasn’t restarted: {{ refused }}
      </p>
      <template #buttons>
        <Button label="Cancel" :disabled="restarting" @click="open = false" />
        <Button
          kind="danger"
          :label="restarting ? 'Restarting…' : 'Restart'"
          :disabled="restarting"
          @click="restart"
        />
      </template>
    </Dialog>
  </div>
</template>

<style scoped>
.restart {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.reasons {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
  margin: 0;
  padding-inline-start: var(--space-4);
}

.offer {
  margin-block-start: var(--space-2);
}

.elsewhere {
  margin: var(--space-2) 0 0;
}

.elsewhere a {
  color: var(--accent-text);
}

.commands {
  margin: var(--space-2) 0 0;
  padding: var(--space-2) var(--space-3);
  overflow-x: auto;
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-control);
  background: var(--surface-open);
  font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace;
  font-size: var(--font-size-small);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.error {
  margin-block-start: var(--space-2);
  color: var(--danger);
  font-size: var(--font-size-small);
}

.said-live:empty {
  display: none;
}
</style>
