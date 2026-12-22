<script setup lang="ts">
// The `?` dialog (P1.11), after microscope's: opened by `?`, it lists every shortcut registered,
// under its group, in the order registered; each key as it is shown, and a screen reader told the
// arrows' and the symbols' names. Each shortcut carries its keys, `data-keys`, by which the shell's
// end-to-end tests tell its own from those the feature phases register.
import { computed } from 'vue'
import Button from '../ui/Button.vue'
import Dialog from '../ui/Dialog.vue'
import { keyNames, useShortcut, useShortcuts, type Shortcut } from './shortcuts'

const open = defineModel<boolean>('open', { required: true })
const { shortcuts } = useShortcuts()

useShortcut({
  keys: '?',
  description: 'These shortcuts',
  group: 'Help',
  run: () => (open.value = true),
})

const groups = computed(() => {
  const byGroup = new Map<string, Shortcut[]>()
  for (const shortcut of shortcuts.value) {
    byGroup.set(shortcut.group, [...(byGroup.get(shortcut.group) ?? []), shortcut])
  }
  return [...byGroup]
})
</script>

<template>
  <Dialog
    v-model:open="open"
    title="Keyboard shortcuts"
    description="Each works anywhere but in a field. Press ? to see them again."
  >
    <div class="groups">
      <div v-for="[group, list] in groups" :key="group" class="group">
        <h3 class="heading">{{ group }}</h3>
        <dl class="list">
          <div
            v-for="shortcut in list"
            :key="shortcut.keys"
            class="shortcut"
            :data-keys="shortcut.keys"
          >
            <dt class="keys">
              <template v-for="(key, i) in keyNames(shortcut.keys)" :key="i">
                <span v-if="i > 0" class="and" aria-hidden="true">+</span>
                <kbd v-if="key.said === undefined" class="key">{{ key.shown }}</kbd>
                <kbd v-else class="key">
                  <span aria-hidden="true">{{ key.shown }}</span>
                  <span class="visually-hidden">{{ key.said }}</span>
                </kbd>
              </template>
            </dt>
            <dd class="does">{{ shortcut.description }}</dd>
          </div>
        </dl>
      </div>
    </div>
    <template #buttons>
      <Button label="Close" @click="open = false" />
    </template>
  </Dialog>
</template>

<style scoped>
/* One grid for every group, so that the descriptions line up from one group to the next. */
.groups {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: var(--space-3) var(--space-4);
}

.group,
.list,
.shortcut {
  display: grid;
  grid-column: 1 / -1;
  grid-template-columns: subgrid;
  row-gap: var(--space-1);
}

.heading {
  grid-column: 1 / -1;
  color: var(--text);
  font-size: var(--font-size-body);
  font-weight: var(--weight-semibold);
}

.shortcut {
  align-items: center;
}

.keys {
  display: flex;
  align-items: center;
  gap: var(--space-1);
}

.key {
  min-inline-size: var(--control-least);
  padding: 0 var(--space-1);
  border: var(--hairline) solid var(--line-field);
  border-radius: var(--radius-control);
  background: var(--surface-pane);
  font-family: inherit;
  font-size: var(--font-size-small);
  text-align: center;
}

.and {
  color: var(--text-muted);
}

.does {
  margin: 0;
}
</style>
