// The stage's part of the Control tab, after microscope's test of its position: where the stage is
// as it moves, and what it is doing, in a line that is always there; the fields following where
// it is, each until it is typed in, and a move to what they say, by Move or Enter, once every
// field takes what is typed; Move as Stop while a move runs, its cancel no failure; Set home; Move
// home and homing only once confirmed; the busy instrument and a failed move said; and a stage in
// alarm, homed, or, if it can't home, unlocked where it stands, each once confirmed, the focus
// kept on the way. Enter that moves hands the focus on to Move, as a click on it leaves it (P4.12).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { LONGEST_POLL } from '../../api'
import { type } from '../../server-ui/testing'
import { until } from '../../ui/testing'
import Control from '../../views/Control.vue'
import { Decoder, Observers } from '../live-image/testing'
import { JOG_INTERVAL_MS } from './jog'
import { STOP } from './sender'
import { ControlService, button, field, key, mountControl } from './testing'
import type { MountedControl } from './testing'

const mounted: MountedControl[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  localStorage.clear()
  new Decoder()
  new Observers()
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
  document.body.innerHTML = ''
})

function open(service: ControlService): MountedControl {
  const m = mountControl(service, Control)
  mounted.push(m)
  return m
}

/** The tab, once it knows where the stage is. */
async function ready(service = new ControlService()): Promise<MountedControl> {
  const m = open(service)
  await until(() => expect(m.find('[data-axis="x"]').textContent).toBe('x 0.0'))
  return m
}

/** What the line says of where the stage is. */
const where = (m: MountedControl) =>
  ['x', 'y', 'z'].map((axis) => m.find(`[data-axis="${axis}"]`).textContent)

/** The fields' values, x, y and z. */
const fields = () => ['x', 'y', 'z'].map((axis) => field('Move to', axis).value)

/** The service's runs followed to their ends: their last poll read. */
const polled = () => vi.advanceTimersByTimeAsync(LONGEST_POLL)

describe('the stage', () => {
  it('shows where it is as it moves, and what it is doing, in a line always there', async () => {
    const service = new ControlService()
    const m = open(service)
    expect(m.find('.where').textContent?.trim()).toBe('Position unknown')
    const status = m.find('.doing')
    expect(status.getAttribute('role')).toBe('status')
    expect(status.textContent).toBe('')
    await until(() => expect(where(m)).toEqual(['x 0.0', 'y 0.0', 'z 0.0']))
    service.at({ x: 1234.56, y: -10, z: -0.04 })
    await until(() => expect(where(m)).toEqual(['x 1234.6', 'y \u221210.0', 'z 0.0']))
    for (const [state, said] of [
      ['moving', 'Moving…'],
      ['jogging', 'Moving…'],
      ['homing', 'Homing…'],
      ['idle', ''],
    ] as const) {
      service.doing(state)
      await until(() => expect(m.find('.doing').textContent).toBe(said))
    }
    expect(m.find('.doing')).toBe(status)
  })

  it('says a jog is under way while a press is held, though the stage is still between steps', async () => {
    const m = await ready()
    key('keydown', 'ArrowUp')
    await nextTick()
    expect(m.find('.doing').textContent).toBe('Moving…')
    key('keyup', 'ArrowUp')
    // Released, a tap's step is let run, and says so until it has.
    await until(() => expect(m.find('.doing').textContent).toBe(''))
  })

  it('says it is moving until the stop after a held press has run, though it is still meanwhile', async () => {
    const service = new ControlService({ holdJogs: true })
    const m = await ready(service)
    key('keydown', 'ArrowUp')
    await until(() => expect(service.runsOf('stage', 'jog')).toHaveLength(1))
    // Held past the interval, the jog is renewed, and the renewal waits behind the first.
    await vi.advanceTimersByTimeAsync(JOG_INTERVAL_MS)
    key('keyup', 'ArrowUp')
    await nextTick()
    // Released, the stage still as the service says: the stop waits behind the jog on its way,
    // which halts what is under way and then moves on.
    expect(m.find('.doing').textContent).toBe('Moving…')
    service.runsOf('stage', 'jog')[0]?.end('completed', { x: 0, y: -100, z: 0 })
    await polled()
    await until(() => expect(service.runsOf('stage', 'jog')).toHaveLength(2))
    expect(service.jogs().at(-1), 'the stop, in place of the renewal').toEqual(STOP)
    expect(m.find('.doing').textContent).toBe('Moving…')
    service.runsOf('stage', 'jog')[1]?.end('completed', { x: 0, y: -100, z: 0 })
    await polled()
    await until(() => expect(m.find('.doing').textContent).toBe(''))
  })

  it('fills the fields in with where it is, and moves to what they say, by Move or Enter', async () => {
    const service = new ControlService()
    service.at({ x: 1, y: 2, z: 3 })
    const m = open(service)
    await until(() => expect(fields()).toEqual(['1', '2', '3']))

    const x = field('Move to', 'x')
    type(x, '1500')
    key('keydown', 'Enter', x)
    await until(() => expect(service.runsOf('stage', 'move_absolute')).toHaveLength(1))
    expect(service.runsOf('stage', 'move_absolute')[0]?.input).toEqual({ x: 1500, y: 2, z: 3 })
    await until(() => expect(button('Stop').classList.contains('danger')).toBe(true))
    expect(button('Set home').disabled).toBe(true)
    expect(button('Move home').disabled).toBe(true)

    // It stopped short: the fields say where.
    service.at({ x: 1400, y: 2, z: 3 })
    service.runsOf('stage', 'move_absolute')[0]?.end('completed', { x: 1400, y: 2, z: 3 })
    await polled()
    await until(() => expect(fields()).toEqual(['1400', '2', '3']))
    expect(button('Move').classList.contains('primary')).toBe(true)

    // Typed, then left for Move, as a pointer leaves it.
    const z = field('Move to', 'z')
    type(z, '-20.5')
    z.dispatchEvent(new FocusEvent('blur'))
    button('Move').click()
    await until(() => expect(service.runsOf('stage', 'move_absolute')).toHaveLength(2))
    expect(service.runsOf('stage', 'move_absolute')[1]?.input).toEqual({ x: 1400, y: 2, z: -20.5 })
    expect(m.all('.notice')).toEqual([])
  })

  it('hands the focus on to Move once Enter moves, as a click leaves it, but not from a field that refuses what is typed', async () => {
    const service = new ControlService()
    await ready(service)
    const x = field('Move to', 'x')
    x.focus()
    type(x, '1,5')
    key('keydown', 'Enter', x)
    await nextTick()
    await nextTick()
    expect(x.getAttribute('aria-invalid')).toBe('true')
    await vi.advanceTimersByTimeAsync(0)
    expect(document.activeElement, 'kept, to be typed in again').toBe(x)
    expect(service.runsOf('stage', 'move_absolute')).toEqual([])

    type(x, '1500')
    // The field's alone: the browser presses no button with it, where the focus goes.
    const enter = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })
    x.dispatchEvent(enter)
    expect(enter.defaultPrevented).toBe(true)
    await until(() => expect(service.runsOf('stage', 'move_absolute')).toHaveLength(1))
    expect(service.runsOf('stage', 'move_absolute')[0]?.input).toEqual({ x: 1500, y: 0, z: 0 })
    await until(() => expect(document.activeElement).toBe(button('Stop')))
    // Kept as Stop becomes Move again, as the move ends.
    service.at({ x: 1500, y: 0, z: 0 })
    service.runsOf('stage', 'move_absolute')[0]?.end('completed', { x: 1500, y: 0, z: 0 })
    await polled()
    await until(() => expect(button('Move').classList.contains('primary')).toBe(true))
    expect(document.activeElement).toBe(button('Move'))
  })

  it('keeps a field as typed as the stage moves, the others following it, until asked to fill them in', async () => {
    const service = new ControlService()
    const m = await ready(service)
    type(field('Move to', 'x'), '250')
    field('Move to', 'x').dispatchEvent(new FocusEvent('blur'))
    service.at({ x: 10, y: 20, z: 30 })
    await until(() => expect(where(m)).toEqual(['x 10.0', 'y 20.0', 'z 30.0']))
    expect(fields()).toEqual(['250', '20', '30'])
    const fill = button('Fill in where it is')
    key('keydown', 'Enter', fill)
    await vi.advanceTimersByTimeAsync(0)
    expect(service.runsOf('stage', 'move_absolute'), 'Enter on a button moves nothing').toEqual([])
    fill.click()
    await nextTick()
    expect(fields()).toEqual(['10', '20', '30'])
  })

  it('follows the stage in its fields however it moves, a jog too, so that a move moves only what is typed', async () => {
    const service = new ControlService()
    const m = await ready(service)
    await until(() => expect(fields()).toEqual(['0', '0', '0']))
    key('keydown', 'ArrowUp')
    key('keyup', 'ArrowUp')
    await until(() => expect(service.jogs()).toHaveLength(1))
    service.at({ x: 0, y: -100, z: 4.5 })
    await until(() => expect(where(m)).toEqual(['x 0.0', 'y \u2212100.0', 'z 4.5']))
    expect(fields()).toEqual(['0', '-100', '4.5'])
    const x = field('Move to', 'x')
    type(x, '1500')
    key('keydown', 'Enter', x)
    await until(() => expect(service.runsOf('stage', 'move_absolute')).toHaveLength(1))
    expect(service.runsOf('stage', 'move_absolute')[0]?.input).toEqual({ x: 1500, y: -100, z: 4.5 })
  })

  it('changes no field under the reader’s hands: one with the focus follows once it is left', async () => {
    const service = new ControlService()
    const m = await ready(service)
    const y = field('Move to', 'y')
    y.focus()
    service.at({ x: 5, y: 6, z: 7 })
    await until(() => expect(where(m)).toEqual(['x 5.0', 'y 6.0', 'z 7.0']))
    expect(fields()).toEqual(['5', '0', '7'])
    y.blur()
    await nextTick()
    expect(fields()).toEqual(['5', '6', '7'])
  })

  it('stops a move asked to stop before it has started', async () => {
    const service = new ControlService()
    await ready(service)
    const route = 'POST /api/v1/stage/move_absolute'
    const served = service.server.routes.get(route) as (request: unknown) => Promise<Response>
    let start: () => void = () => undefined
    const held = new Promise<void>((resolve) => (start = resolve))
    service.server.routes.set(route, async (request: unknown) => {
      await held
      return served(request)
    })
    button('Move').click()
    const stop = await until(() => button('Stop'))
    stop.click()
    await vi.advanceTimersByTimeAsync(0)
    expect(service.runsOf('stage', 'move_absolute')).toEqual([])
    start()
    await until(() =>
      expect(service.server.requests('DELETE /api/v1/action_invocations/run-1')).toHaveLength(1),
    )
    await polled()
    await until(() => expect(button('Move')).toBe(stop))
    expect(service.runsOf('stage', 'move_absolute')[0]?.record.status).toBe('cancelled')
    expect(document.body.querySelectorAll('.notice')).toHaveLength(0)
  })

  it('moves only once every field takes what is typed', async () => {
    const service = new ControlService()
    await ready(service)
    const y = field('Move to', 'y')
    type(y, '1,5')
    key('keydown', 'Enter', y)
    await nextTick()
    await nextTick()
    expect(y.getAttribute('aria-invalid')).toBe('true')
    button('Move').click()
    await vi.advanceTimersByTimeAsync(0)
    await nextTick()
    expect(service.runsOf('stage', 'move_absolute')).toEqual([])

    type(y, '1.5')
    key('keydown', 'Enter', y)
    await until(() => expect(service.runsOf('stage', 'move_absolute')).toHaveLength(1))
    expect(service.runsOf('stage', 'move_absolute')[0]?.input).toEqual({ x: 0, y: 1.5, z: 0 })
  })

  it('stops a move while it runs, and says nothing of its cancel', async () => {
    const service = new ControlService()
    const m = await ready(service)
    button('Move home').click()
    await until(() => expect(m.find('[role="dialog"]')).toBeDefined())
    button('Move home', m.find('[role="dialog"]')).click()
    await until(() => expect(service.runsOf('stage', 'move_to_origin')).toHaveLength(1))
    const stop = await until(() => button('Stop'))
    stop.click()
    await until(() =>
      expect(service.server.requests('DELETE /api/v1/action_invocations/run-1')).toHaveLength(1),
    )
    await polled()
    await until(() => expect(button('Move')).toBe(stop))
    expect(service.runsOf('stage', 'move_to_origin')[0]?.record.status).toBe('cancelled')
    expect(m.all('.notice')).toEqual([])
  })

  it('sets home, and moves home only once that is confirmed', async () => {
    const service = new ControlService()
    service.at({ x: 50, y: 60, z: 7 })
    const m = open(service)
    await until(() => expect(fields()).toEqual(['50', '60', '7']))
    button('Set home').click()
    await until(() => expect(service.runsOf('stage', 'set_zero_position')).toHaveLength(1))
    service.at({ x: 0, y: 0, z: 0 })
    service.runsOf('stage', 'set_zero_position')[0]?.end('completed', { x: 0, y: 0, z: 0 })
    await polled()
    await until(() => expect(fields()).toEqual(['0', '0', '0']))

    button('Move home').click()
    const dialog = await until(() => m.find('[role="dialog"]'))
    expect(dialog.textContent).toContain('Move to (0, 0, 0)?')
    expect(dialog.textContent).toContain('Remove your sample first: the stage may travel far.')
    button('Cancel', dialog).click()
    await until(() => expect(m.all('[role="dialog"]')).toEqual([]))
    expect(service.runsOf('stage', 'move_to_origin')).toEqual([])

    button('Move home').click()
    button('Move home', await until(() => m.find('[role="dialog"]'))).click()
    await until(() => expect(service.runsOf('stage', 'move_to_origin')).toHaveLength(1))
  })

  it('says when the microscope is busy, and why a move failed', async () => {
    const service = new ControlService()
    const m = await ready(service)
    button('Move').click()
    await until(() => expect(service.runsOf('stage', 'move_absolute')).toHaveLength(1))
    service
      .runsOf('stage', 'move_absolute')[0]
      ?.end('error', null, 'busy: the instrument is held by “Capture”')
    await polled()
    const notice = await until(() => m.find('.notice'))
    expect(notice.textContent).toContain('The microscope is busy')
    expect(notice.textContent).toContain('busy: the instrument is held by “Capture”')

    button('Set home').click()
    await until(() => expect(service.runsOf('stage', 'set_zero_position')).toHaveLength(1))
    expect(m.all('.notice'), 'a new try clears what failed before').toEqual([])
    service.runsOf('stage', 'set_zero_position')[0]?.end('error', null, 'hardware: no answer')
    await polled()
    await until(() => expect(m.find('.notice').textContent).toContain('Home couldn’t be set'))
    button('Dismiss: Home couldn’t be set').click()
    await until(() => expect(m.all('.notice')).toEqual([]))
  })

  it('says it is in alarm, and homes it once that is confirmed, the focus kept on the way', async () => {
    const service = new ControlService()
    const m = await ready(service)
    expect(m.all('.notice')).toEqual([])
    service.doing('alarm')
    const alarm = await until(() => m.find('.notice.warning'))
    expect(alarm.textContent).toContain('The stage is in alarm')
    const out = button('Home the stage', alarm)
    out.focus()
    out.click()
    const dialog = await until(() => m.find('[role="dialog"]'))
    expect(dialog.textContent).toContain('Home the stage?')
    button('Home', dialog).click()
    await until(() => expect(service.runsOf('stage', 'home')).toHaveLength(1))
    // Busy, the way out takes no press, but keeps the focus the dialog gave back.
    await until(() => expect(m.all('[role="dialog"]')).toEqual([]))
    expect(out.disabled).toBe(false)
    expect(out.getAttribute('aria-disabled')).toBe('true')
    expect(document.activeElement).toBe(out)
    out.click()
    await nextTick()
    expect(m.all('[role="dialog"]'), 'pressed while busy').toEqual([])
    // Out of alarm, its notice goes, and the focus goes on to Stop, Move as the stage homes.
    service.doing('homing')
    await until(() => expect(m.all('.notice')).toEqual([]))
    await until(() => expect(document.activeElement).toBe(button('Stop')))
    service.runsOf('stage', 'home')[0]?.end('completed', { x: 0, y: 0, z: 0 })
    service.doing('idle')
    await polled()
    await until(() => expect(document.activeElement).toBe(button('Move')))
  })

  it('leaves the focus where it is as the alarm ends, unless it was in the alarm’s notice or dialog', async () => {
    const service = new ControlService()
    const m = await ready(service)
    service.doing('alarm')
    const alarm = await until(() => m.find('.notice.warning'))
    const z = field('Move to', 'z')
    z.focus()
    service.doing('idle')
    await until(() => expect(m.all('.notice')).toEqual([]))
    await nextTick()
    expect(document.activeElement).toBe(z)
    // Asked, and the alarm ended by itself meanwhile: the question goes, the focus on to Move.
    service.doing('alarm')
    const again = await until(() => m.find('.notice.warning'))
    expect(again).not.toBe(alarm)
    button('Home the stage', again).click()
    await until(() => m.find('[role="dialog"]'))
    service.doing('idle')
    await until(() => expect(m.all('[role="dialog"]')).toEqual([]))
    await until(() => expect(document.activeElement).toBe(button('Move')))
    expect(service.runsOf('stage', 'home')).toEqual([])
  })

  it('unlocks a stage in alarm that can’t home, where it stands, once that is confirmed', async () => {
    const service = new ControlService({ homes: false })
    const m = await ready(service)
    await until(() =>
      expect(service.server.requests('GET /api/v1/stage/capabilities')).toHaveLength(1),
    )
    service.doing('alarm')
    const alarm = await until(() => m.find('.notice.warning'))
    expect(alarm.textContent).toContain('The stage is in alarm')
    await until(() => expect(alarm.textContent).toContain('it can’t home'))
    expect(() => button('Home the stage', alarm)).toThrow()
    // Asked, and let be: nothing is run.
    button('Unlock the stage', alarm).click()
    let dialog = await until(() => m.find('[role="dialog"]'))
    expect(dialog.textContent).toContain('Unlock the stage?')
    expect(dialog.textContent).toContain('the position it shows may be off')
    expect(dialog.textContent).not.toContain('remove your sample')
    button('Cancel', dialog).click()
    await until(() => expect(m.all('[role="dialog"]')).toEqual([]))
    expect(service.runsOf('stage', 'home')).toEqual([])
    // Confirmed: `home`, which unlocks it.
    const unlock = button('Unlock the stage', alarm)
    unlock.focus()
    unlock.click()
    dialog = await until(() => m.find('[role="dialog"]'))
    button('Unlock', dialog).click()
    await until(() => expect(service.runsOf('stage', 'home')).toHaveLength(1))
    await until(() => expect(document.activeElement).toBe(unlock))
    service.runsOf('stage', 'home')[0]?.end('completed', { x: 0, y: 0, z: 0 })
    service.doing('idle')
    await polled()
    await until(() => expect(m.all('.notice')).toEqual([]))
    // Its notice gone, the focus went on to Move.
    await until(() => expect(document.activeElement).toBe(button('Move')))
  })

  it('says why a stage that can’t home didn’t unlock, and is still in alarm', async () => {
    const service = new ControlService({ homes: false })
    const m = await ready(service)
    await until(() =>
      expect(service.server.requests('GET /api/v1/stage/capabilities')).toHaveLength(1),
    )
    service.doing('alarm')
    const alarm = await until(() => m.find('.notice.warning'))
    await until(() => expect(alarm.textContent).toContain('it can’t home'))
    button('Unlock the stage', alarm).click()
    button('Unlock', await until(() => m.find('[role="dialog"]'))).click()
    await until(() => expect(service.runsOf('stage', 'home')).toHaveLength(1))
    service
      .runsOf('stage', 'home')[0]
      ?.end('error', null, 'hardware: the stage can’t leave alarm: the controller is in Door')
    await polled()
    const failed = await until(() => m.find('.notice.danger'))
    expect(failed.textContent).toContain('The stage didn’t unlock')
    expect(failed.textContent).toContain('the controller is in Door')
    expect(m.find('.notice.warning').textContent).toContain('Unlock the stage')
  })

  it('without a stage, says where nothing is and moves nothing', async () => {
    const service = new ControlService({ stage: false })
    const m = open(service)
    await until(() =>
      expect(service.server.requests('GET /api/v1/thing_descriptions/')).toHaveLength(1),
    )
    await nextTick()
    expect(m.find('.where').textContent?.trim()).toBe('Position unknown')
    for (const label of ['Move up', 'Focus down', 'Move', 'Set home', 'Move home']) {
      expect(button(label).disabled, label).toBe(true)
    }
    key('keydown', 'ArrowUp')
    key('keyup', 'ArrowUp')
    await vi.advanceTimersByTimeAsync(1_000)
    expect(service.server.received.filter((r) => r.method === 'POST')).toEqual([])
  })
})
