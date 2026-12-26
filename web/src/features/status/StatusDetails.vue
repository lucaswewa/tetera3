<script setup lang="ts">
// The status's details (P1.21), after Tetera's `web/src/features/status/SubsystemsList.vue`: the
// microscope's level and when its status last changed; each device's level, as an icon and a
// word, with why and since when; the microscope's computer, its disk, memory and GPU, each as a
// device is, with what it last read, or why it isn't checked; the extensions (P2.18); the jobs
// running and waiting; and who holds the instrument's lock and who waits for it, as the service
// last said them. Without a status to show, why not.
import { computed, useId } from 'vue'
import { useConnectionStore } from '../../api'
import LevelIcon from './LevelIcon.vue'
import { CHECKS, LOOKS, ROLES, clockTime, type JobSummary } from './levels'
import { useInstrumentStatus } from './status'

const store = useInstrumentStatus()
const connection = useConnectionStore()
/** Its headings' ids' stem, its own wherever it is shown. */
const id = useId()

/** Why there is no status to show, or why what shows may be out of date. */
const note = computed(() => {
  const away = connection.state === 'reconnecting' || connection.state === 'lost'
  const unread = store.unread === undefined ? '' : `The status couldn’t be read: ${store.unread}. `
  if (store.status === undefined) {
    if (away) return 'The microscope doesn’t answer, so its status isn’t known.'
    if (connection.state === 'connected' && !store.offered) {
      return 'The service doesn’t say how the microscope is.'
    }
    return unread === '' ? 'The status hasn’t been read yet.' : unread.trim()
  }
  if (store.level === 'unknown') {
    return away
      ? 'The microscope doesn’t answer: this is its status as it last said it.'
      : `${unread}It hasn’t been confirmed for a while: this is how it was last said.`
  }
  return undefined
})

const STATES: Readonly<Record<JobSummary['state'], string>> = {
  queued: 'Waiting',
  running: 'Running',
  succeeded: 'Done',
  failed: 'Failed',
  cancelled: 'Cancelled',
}

/** What a job is doing, and since when. */
function jobSaid(job: JobSummary): string {
  const since = job.state === 'running' && job.started != null ? job.started : job.submitted
  return `${STATES[job.state] ?? job.state} since ${clockTime(since)}`
}

/** Who a piece of work is for, if it says. */
const forWhom = (owner: string) => (owner === '' ? '' : `, for ${owner}`)

/** The service's words as a sentence: begun with a capital, and ended. */
function sentence(text: string): string {
  const trimmed = text.trim()
  if (trimmed === '') return trimmed
  const begun = trimmed.charAt(0).toUpperCase() + trimmed.slice(1)
  return /[.!?…]$/.test(begun) ? begun : `${begun}.`
}

/** How many packages loaded, in words. */
const loadedSaid = (loaded: number) =>
  loaded === 1 ? '1 package loaded' : `${loaded} packages loaded`
</script>

<template>
  <div class="status-details">
    <p v-if="note !== undefined" class="note" data-note>{{ note }}</p>
    <template v-if="store.status !== undefined">
      <p class="overall" :data-level="store.status.level">
        <LevelIcon :level="store.status.level" large />
        <span>
          <strong>{{ LOOKS[store.status.level].word }}</strong>
          <span class="when"> · last changed {{ clockTime(store.status.at) }}</span>
        </span>
      </p>
      <section :aria-labelledby="`${id}-devices`">
        <h3 :id="`${id}-devices`">Devices</h3>
        <p v-if="store.status.devices.length === 0" class="none">
          The configuration names no device.
        </p>
        <ul v-else class="devices">
          <li
            v-for="device in store.status.devices"
            :key="device.role"
            :data-role="device.role"
            :data-level="device.level"
          >
            <p class="device">
              <LevelIcon :level="device.level" />
              <strong>{{ ROLES[device.role] ?? device.role }}</strong>
              <span v-if="device.kind != null" class="kind">{{ device.kind }}</span>
              <span class="level">{{ LOOKS[device.level].word }}</span>
            </p>
            <ul v-if="device.reasons.length > 0" class="reasons">
              <li v-for="reason in device.reasons" :key="reason">{{ reason }}</li>
            </ul>
            <p class="when">Since {{ clockTime(device.since) }}</p>
          </li>
        </ul>
      </section>
      <section :aria-labelledby="`${id}-host`" data-host>
        <h3 :id="`${id}-host`">The microscope’s computer</h3>
        <p v-if="store.status.host_unread != null" class="none" data-host-unread>
          {{ sentence(store.status.host_unread) }}
        </p>
        <p v-else-if="(store.status.host ?? []).length === 0" class="none" data-host-unread>
          Its disk, memory and GPU haven’t been checked yet.
        </p>
        <ul v-else class="devices checks">
          <li
            v-for="one in store.status.host"
            :key="one.check"
            :data-check="one.check"
            :data-level="one.level"
          >
            <p class="device">
              <LevelIcon :level="one.level" />
              <strong>{{ CHECKS[one.check] ?? one.check }}</strong>
              <span class="level">{{ LOOKS[one.level].word }}</span>
            </p>
            <p class="reading">{{ one.reading }}</p>
            <ul v-if="one.reasons.length > 0" class="reasons">
              <li v-for="reason in one.reasons" :key="reason">{{ reason }}</li>
            </ul>
            <p class="when">Since {{ clockTime(one.since) }}</p>
          </li>
        </ul>
      </section>
      <section
        v-if="store.status.extensions != null"
        :aria-labelledby="`${id}-extensions`"
        data-extensions
        :data-level="store.status.extensions.level"
      >
        <h3 :id="`${id}-extensions`">Extensions</h3>
        <p class="device">
          <LevelIcon :level="store.status.extensions.level" />
          <strong>{{ loadedSaid(store.status.extensions.loaded) }}</strong>
          <span class="level">{{ LOOKS[store.status.extensions.level].word }}</span>
        </p>
        <ul v-if="store.status.extensions.reasons.length > 0" class="reasons">
          <li v-for="reason in store.status.extensions.reasons" :key="reason">{{ reason }}</li>
        </ul>
      </section>
      <section :aria-labelledby="`${id}-jobs`">
        <h3 :id="`${id}-jobs`">Jobs</h3>
        <p v-if="store.status.jobs.length === 0" class="none">No job is running or waiting.</p>
        <ul v-else class="jobs">
          <li v-for="job in store.status.jobs" :key="job.id" :data-state="job.state">
            <strong>{{ job.title }}</strong>
            <span class="when">{{ jobSaid(job) }}{{ forWhom(job.owner) }}</span>
          </li>
        </ul>
      </section>
      <section :aria-labelledby="`${id}-lock`">
        <h3 :id="`${id}-lock`">The instrument’s lock</h3>
        <p v-if="store.status.lock.holder == null" class="none" data-lock="free">
          Free: nothing holds the instrument.
        </p>
        <p v-else data-lock="held">
          Held by <strong>{{ store.status.lock.holder.claim.title }}</strong><span class="when"
            >{{ forWhom(store.status.lock.holder.claim.owner) }}, since
            {{ clockTime(store.status.lock.holder.since.utc) }}</span
          >
        </p>
        <template v-if="(store.status.lock.waiting ?? []).length > 0">
          <p class="waiting-title">Waiting for it, first first:</p>
          <ol class="waiting">
            <li v-for="(claim, i) in store.status.lock.waiting" :key="`${claim.work.id}-${i}`">
              {{ claim.title }}{{ forWhom(claim.owner) }}
            </li>
          </ol>
        </template>
      </section>
    </template>
  </div>
</template>

<style scoped>
.status-details {
  display: grid;
  gap: var(--space-4);
}

section {
  display: grid;
  gap: var(--space-2);
}

h3 {
  margin: 0;
  font-size: var(--font-size-body);
  font-weight: var(--weight-semibold);
}

p {
  margin: 0;
}

ul,
ol {
  margin: 0;
  padding: 0;
  list-style: none;
}

.overall,
.device {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}

.devices,
.jobs {
  display: grid;
  gap: var(--space-3);
}

.jobs li {
  display: grid;
}

.kind,
.level,
.reading,
.when,
.none,
.note,
.waiting-title {
  color: var(--text-muted);
}

.reasons,
.reading,
.devices .when {
  padding-inline-start: calc(var(--icon) + var(--space-2));
  overflow-wrap: anywhere;
}

.reasons li {
  overflow-wrap: anywhere;
}

.waiting {
  display: grid;
  gap: var(--space-1);
  padding-inline-start: var(--space-4);
  list-style: decimal;
}
</style>
