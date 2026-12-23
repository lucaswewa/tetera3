<script setup lang="ts">
// The Gallery's pages (P1.27): the page before and the next, and the pages between, the first
// and the last always, those beside the page shown, and a gap for the rest. The page shown is
// marked as the current one, for a screen reader too.
import { computed } from 'vue'
import IconButton from '../../ui/IconButton.vue'
import { pageList } from './pages'

const props = defineProps<{ count: number }>()
const page = defineModel<number>({ required: true })

const items = computed(() => pageList(page.value, props.count))
</script>

<template>
  <nav class="pages" aria-label="Pages">
    <IconButton
      icon="left"
      label="The page before"
      :disabled="page <= 1"
      @click="page = Math.max(1, page - 1)"
    />
    <ul class="list">
      <li v-for="(item, i) in items" :key="i">
        <span v-if="item === 'gap'" class="gap" aria-hidden="true">…</span>
        <button
          v-else
          type="button"
          class="button bare"
          :class="{ current: item === page }"
          :aria-label="`Page ${item}`"
          :aria-current="item === page ? 'page' : undefined"
          @click="page = item"
        >
          {{ item }}
        </button>
      </li>
    </ul>
    <IconButton
      icon="right"
      label="The next page"
      :disabled="page >= count"
      @click="page = Math.min(count, page + 1)"
    />
  </nav>
</template>

<style scoped src="../../ui/button.css"></style>
<style scoped>
.pages {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-1);
}

.list {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  margin: 0;
  padding: 0;
  list-style: none;
}

.list .button {
  min-inline-size: var(--control);
  padding: 0 var(--space-2);
}

.list .current {
  border-color: var(--line-field);
  background: var(--accent-tint);
  color: var(--accent-text);
}

.gap {
  display: inline-flex;
  justify-content: center;
  min-inline-size: var(--control-compact);
  color: var(--text-muted);
}
</style>
