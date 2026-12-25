// What makes a dialog modal: the page hidden from a screen reader but for what is kept, and shown
// again as it was; and what is open over what, in the order it opened.
import { afterEach, describe, expect, it } from 'vitest'
import { effectScope, ref } from 'vue'
import { hideOthers, useLayer } from './modal'

const added: Element[] = []
afterEach(() => added.splice(0).forEach((element) => element.remove()))

/** `html` put at the end of the body, its elements found by id. */
function body(html: string) {
  const template = document.createElement('template')
  template.innerHTML = html
  for (const element of [...template.content.children]) {
    document.body.append(element)
    added.push(element)
  }
  return (id: string) => {
    const found = document.getElementById(id)
    if (found === null) throw new Error(`no #${id}`)
    return found
  }
}

const hidden = (element: Element) => element.getAttribute('aria-hidden')

describe('hiding the page', () => {
  it('hides all but what is kept, the live regions and the scripts, and shows it again', () => {
    const at = body(`
      <div id="app"><header id="top"></header><p id="said" aria-live="polite"></p><main id="main"></main></div>
      <script id="script" type="text/plain"></script>
      <div id="already" aria-hidden="true"></div>
      <div id="shown" aria-hidden="false"></div>
      <div id="kept"><button id="inside"></button></div>
    `)
    const reveal = hideOthers(at('kept'))
    expect(hidden(at('top')), 'beside a live region').toBe('true')
    expect(hidden(at('main')), 'beside a live region').toBe('true')
    expect(hidden(at('shown')), 'said shown').toBe('true')
    for (const id of ['app', 'said', 'script', 'kept', 'inside']) expect(hidden(at(id)), id).toBeNull()
    reveal()
    for (const id of ['top', 'main', 'shown']) expect(at(id).hasAttribute('aria-hidden'), id).toBe(false)
    expect(hidden(at('already')), 'hidden before').toBe('true')
    reveal()
    expect(hidden(at('already')), 'hidden before, shown twice').toBe('true')
  })

  it('keeps what a dialog over another hides too hidden until both have shown it', () => {
    const at = body('<div id="page"></div><div id="first"></div><div id="second"></div>')
    const first = hideOthers(at('first'))
    expect(hidden(at('second')), 'the second, before it opens').toBe('true')
    const second = hideOthers(at('second'))
    expect(hidden(at('first')), 'the first, under the second').toBe('true')
    second()
    expect(at('first').hasAttribute('aria-hidden'), 'the first, the second gone').toBe(false)
    expect(hidden(at('page')), 'the page, the first still open').toBe('true')
    second()
    expect(hidden(at('page')), 'the page, the second shown again twice').toBe('true')
    first()
    expect(at('page').hasAttribute('aria-hidden'), 'the page, both gone').toBe(false)
  })

  it('hides nothing for what is not on the page', () => {
    const at = body('<div id="page"></div>')
    hideOthers(document.createElement('div'))
    expect(at('page').hasAttribute('aria-hidden')).toBe(false)
  })
})

describe('what is open over what', () => {
  it('is what opened after, while it is open, and what of that holds the pointer', () => {
    const scope = effectScope()
    const [dialog, tooltip, list] = [ref(true), ref(false), ref(false)]
    const [overDialog, overTooltip] = scope.run(() => [
      useLayer(dialog, true),
      useLayer(tooltip, false),
      useLayer(list, true),
    ]) ?? []
    expect(overDialog?.covered(), 'alone').toBe(false)
    tooltip.value = true
    expect(overDialog?.covered(), 'a tooltip over it').toBe(true)
    expect(overDialog?.held.value, 'a tooltip over it').toBe(false)
    list.value = true
    expect(overDialog?.held.value, 'a list over it').toBe(true)
    expect(overTooltip?.held.value, 'a list over the tooltip').toBe(true)
    list.value = false
    tooltip.value = false
    expect(overDialog?.covered(), 'both closed').toBe(false)
    expect(overDialog?.held.value, 'both closed').toBe(false)
    // Opened again, a layer is over what is open.
    tooltip.value = true
    dialog.value = false
    dialog.value = true
    expect(overTooltip?.covered(), 'the dialog opened again over the tooltip').toBe(true)
    expect(overDialog?.covered(), 'the dialog, opened again').toBe(false)
    scope.stop()
  })

  it('lets go of a layer whose owner is gone, though it was open', () => {
    const dialog = effectScope()
    const over = dialog.run(() => useLayer(ref(true), true))
    const list = effectScope()
    list.run(() => useLayer(ref(true), true))
    expect(over?.held.value).toBe(true)
    list.stop()
    expect(over?.held.value).toBe(false)
    dialog.stop()
  })
})
