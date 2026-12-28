# ADR-0037: Devices from libraries

- **Status:** Accepted
- **Date:** 2026-12-26
- **Phase:** P2.25
- **Amends:** ADR-0029, the Rust ABI: rules 1, 3, 7, 8, 9 and 12, as rule 12 below says.
- **Amended:** 2026-12-27, by P0.01, after P2.23. ABI 1 froze with the extension API's 1.0, as this phase left it (Context). A camera writing into the host's buffers itself (decision 8), and a grace of each device's own (To watch), are a 1.x's additions; one grace for every device stays ([ADR-0035](0035-the-extension-api-1-0.md), decisions 8, 10 and 13).
- **Amended:** 2026-12-27, by P2.27. A library's camera's capabilities are asked each time, as setting a vendor feature can change them; ABI 1 had the call (decision 6, [ADR-0038](0038-the-cameras-contract-as-a-real-camera-keeps-it.md)). A run now makes the same call of the host's camera, `camera.capabilities`, so it is no longer a device's alone (ADR-0029, rule 12).

## Context

- **A third party's device,** a camera, a stage or a light, is written in Rust against `tetera-ext-api` alone, as a `DeviceProvider` registered with `Registrar::device`, and built as a library (ADR-0029). The server makes it for its role as it makes a built-in device: by its kind, from the configuration, with its settings read from the store.
- **The HAL's traits** are what the server calls: `Camera`, `Stage` and `Illumination` (plan §4.2). Their calls may come from any of the server's threads at once. A camera delivers its frames to the server's sink on threads of its own, and every device pushes events to its subscribers.
- **A device keeps the host's time:** a built-in is given the host's clock, so that its frames and events are stamped on the instrument's time, and a test drives it on a `ManualClock`.
- **The library is native code in the server's process.** The host can't stop one of its threads, can't free what it may still write, and can't unload it (ADR-0029).
- **A run's calls** already cross ABI 1 as JSON, one call each (P2.12), and a frame's samples cross in buffers the host owns (P2.10b).
- **ABI 1 grows at its tables' ends** until the extension API's 1.0 freezes it (P2.23).

## Decision

1. **A provider crosses as data, and its calls across.**
   - **Its descriptor,** with its settings' schema and panel, is given whole in the library's description, as a workflow's is (ADR-0029, rule 8). The host reads it as a `DeviceDescriptor` and checks a proxy of it with `devices::check`, the check the registrar gives its own providers. A provider for the objective turret is refused, named: the turret waits for a phase that needs it.
   - **Its settings** are read and written by that schema, checked by the host within the subset it checks, as a library's workflow's are. Their migrations, and their own check, are the library's, through the extension's `migrate` and `check`, which take the settings' owner: a workflow's ID, or `device.<kind>`, which no workflow's ID can be, as a workflow's has no `.`.
   - **`create`** is a call across: the host checks the settings through the library's `check`, then asks the library to make the device. *Why:* the descriptor is what the server shows and checks, so it is data the host holds; the settings' Rust type and the factory are the library's, so they are calls.
2. **What `create` is given:** the device's settings, as JSON; the host's clock, lent across; and nothing of the devices made before it: a library's provider sees none in M2. The library keeps the device behind a handle, a number the host holds. *Why:* a library's device must keep the host's time for its frames and events to be the instrument's, and for a test to drive it; lending devices across can wait for a device that needs another.
3. **The device's context.** With `create` the host lends the library a second context, the device's own, separate from the call's, and its table for as long. The host's device functions take it, from any of the library's threads at once, from `create` until `close` returns. In the library, the glue lends it behind a count of the host's functions running, which `close` waits for once it has ended the lend. *Why:* a device works between the host's calls, on threads of its own: its stream, its timers, its events. The call's context is the host's for one call on one thread (ADR-0029, rule 7), so these need one that lives as long as the device.
4. **The host's functions on a device's context:**
   - **`stamp`** gives the host's clock: its monotonic time and UTC, from one reading.
   - **`begin`, `wait` and `wake`:** a wait on the host's clock, until a deadline, unless it is woken. `begin` numbers it, `wait` waits, and `wake` wakes it, from any thread, before or during the wait. The library's clock wakes a wait as its cancel comes. A wait the device is closing ends at once.
   - **`event`** takes one of the device's events, as JSON, into its proxy's channel.
   - **`frame`** lends a buffer for a frame of a call's, as a layout says. **`deliver`** gives it back, as the frame, with its metadata, or unused. **`ended`** says that a stream's sink has been let go of.

   *Why:* a clock read and a frame lent happen many times a second, so they are functions with typed arguments, not JSON calls, which would need a reply kept per thread.
5. **The extension's functions for a device:** `create`; `call`, one of a device's calls; `abort`, which ends a call, from any thread; and `close`, which drops the device. ABI 1's extension's table is 112 bytes from P2.25, and the host's 128: a library built before is refused, to be built again (ADR-0029, rule 3).
6. **A device's calls cross as a run's do,** one `call` of JSON each: `{"call": "camera.snap", "timeout": …}`, named and shaped as a run's calls of the same device, with the calls a run doesn't make added: each device's `capabilities`, and the camera's `start`. The answer is JSON, through the host's `answer`; a failure is the call's error, its kind kept.
   - **Each call is numbered by the host,** never 0, so that `abort` and the frames know which call they are for.
   - **They may come from any of the host's threads at once,** as the HAL's traits allow. The library runs each on the thread it is called on.
   - **Capabilities are asked as the device is made.** A stage's and a light's are kept: they say what the device is, and don't change. A camera's are asked again each time they are wanted, as setting a vendor feature can change them (ADR-0038).
   - **A device's call the HAL can't fail,** as `config`, answers the last value it gave if the library fails it, and the device is failed.

   - **A call whose arguments JSON can't carry,** as a number that isn't finite, which would cross as `null`, is refused before it crosses, as an invalid argument, as the HAL's devices refuse such a value: the host checks that each call reads back as itself.

   *Why:* the same JSON as a run's, from the same types, can't drift apart from it, and a function a call would be dozens of signatures to pin.
7. **A call's timeout and cancel.** `snap` and each device's `wait` give the library their timeout, in the call's JSON, and their cancel crosses as `abort`: the host aborts the call when its caller's cancel comes, and the library's call ends as cancelled, as the library's device sees its own cancel come. The host runs each such call on a thread of its own, and waits for its answer for the timeout and a grace, 10 seconds, on the system's clock. An abort may come before its call reaches the library: the glue keeps the numbers of the last 256 calls aborted so, and such a call begins cancelled.

   **A call that outlasts its timeout by the grace is abandoned, and the device is failed.** The host aborts the call, answers its caller `Timeout`, or `Cancelled` if its caller cancelled it, saying that the device didn't keep its timeout, and fails the device (rule 10). The call's thread is left to the library: when it returns, if it ever does, its answer is dropped, and a frame it delivers is refused. Buffers lent for it are kept for good.

   *Why:*
   - **the host can't stop the library's thread,** so the only way to end the caller's wait is to stop waiting for it;
   - **a device that doesn't keep its timeouts can't be trusted** with the instrument's next call: a stage that doesn't end its wait may still be moving, and a camera that doesn't end its snap holds a buffer the host can't free. Failing it stops the server sending it more, and says why in its status;
   - **the grace** keeps a device that is late by a moment, on a loaded machine, from being failed: the timeout is the device's to keep, and the grace is for scheduling;
   - **the system's clock,** not the device's: the host's watch on a library is the server's, not the instrument's. A device on a `ManualClock` is given its time as its test gives it, and the grace is only for one that never answers;
   - **one thread per timed call:** they come a few times a second at most, and a thread lets the caller return when the library doesn't. A call with no timeout runs on its caller's thread, and is waited for, as a built-in's is.
8. **A camera's frames are written into buffers the host lends,** at the size the frame's layout says, from a pool of four buffers the host keeps for the device's last layout. The glue copies each frame the library's camera gives, from a snap or to its sink, into one, and delivers it, with its metadata: a stream's to the host's sink, on the library's thread; a snap's into the call, which answers with it.
   - **A full pool drops the frame:** the glue says so in a `Dropped` event, as a camera with no buffer free does.
   - **A buffer kept past its delivery is refused:** one still lent when its call or its stream ends, one delivered twice, or one the host didn't lend. The host keeps such a buffer for good, as the library may still write into it, and fails the device.
   - **A stream** is numbered by the `start` call that began it. It ends as the library lets go of its sink, which the glue says through `ended`, or as `stop` returns, whichever comes first: the host then lets go of its own sink, so that once `stop` returns, nothing holds it. A frame for a stream that has ended is refused, and dropped.

   *Why:* the host owns every buffer (ADR-0029, rule 2), so a frame the server keeps is never in the library's memory, which a library may reuse; and the glue copies, as the HAL's frames own their buffers, so that a device written for the server streams across unchanged. P2.23 may let a camera write into the host's buffers itself.
9. **Events are pushed across in order,** each device's into its proxy's channel, as the HAL's subscribers read them. The glue subscribes to the device twice: one channel it drains, and one whose every event rings a thread of its own, which drains the first. Every call drains it too, on its own thread, before it answers. *Why:* an event emitted in a call, as `Stopped` in `stop`, is in its proxy's channel before the call returns, as a built-in's is, and one emitted between calls crosses as soon as it is emitted, in order, whichever thread drains it.
10. **A device is failed,** never the server, by a panic in any of its calls, which is caught at the boundary and said as that call's error; by an answer or a request that isn't ABI 1's; by a buffer kept past its delivery; and by a call that outlasts its timeout. From then on:
    - **its status says why:** it emits an `Error` event saying why, and `Stopped` if it was streaming, which ends its stream. A subscriber who comes after is told the `Error` first: the server's status follows its devices once the server has started, after the acquisition has started the camera's stream, which may be what failed it;
    - **its calls are refused** as hardware errors, ``the device `<kind>` of extension `<id>` failed: <why>``, but those the HAL can't fail, which answer the last value each gave: its capabilities, its configuration, its features, its backlash, and that it doesn't stream. A call during which the device was failed, as by a buffer one of its threads gave back twice, is refused too. `stop` answers that it has stopped, without asking the library, as its stream has ended;
    - **its events are dropped:** its proxy has said why, and an event its library still gives, as `Started`, would say that it works again;
    - **its library stays loaded** (ADR-0029), and the device is closed as the server drops it.

    *Why:* a device that panicked may be in any state, and the server can't tell what its library still does; refusing its calls keeps the instrument still, and keeps the server's threads its own.
11. **A device dropped,** as the server drops it, stops its stream first, through `stop`; then the host ends its waits and refuses new ones, and `close` drops the library's device, once the host's functions it calls have returned. Its buffers are released: the host's pool goes with the device, and a buffer the library still holds is kept for good. A call still running in the library, abandoned, keeps its device until it returns. *Why:* a stream that outlived its device would deliver into a sink the server has let go of, and a wait that outlived it would hold its thread; dropping in this order leaves nothing of the device on the host.
12. **ADR-0029 is amended:**
    - **rule 1:** the extension's table gains `create`, `call`, `abort` and `close`; the host's, `stamp`, `begin`, `wait`, `wake`, `event`, `frame`, `deliver` and `ended`;
    - **rule 3:** the tables are 112 and 128 bytes, and a library built before P2.25 is refused, to be built again;
    - **rule 7:** a third exception: a device's context, and the host's functions that take it, from any of the library's threads at once, from `create` until `close` returns; and `abort`, from any thread, at any time, as `cancel` is;
    - **rule 8:** a library registers devices: each device's descriptor, given whole, passes `devices::check`, and the objective turret is refused, named;
    - **rule 9:** the manifest's `devices` are compared with the kinds the library registers;
    - **rule 12:** a device's events cross, but a library's run still doesn't stream the camera.

## Consequences

- **Gains:**
  - a device's code is the same in the server and in a DLL, and the HAL's suites pass on a library's devices as on the fakes built in;
  - a library's device keeps the host's time, so a test drives it on a `ManualClock`;
  - a panic, a buffer kept, and a call that outlasts its timeout each fail the device with why, and the server goes on;
  - the server's frames are the host's own, so a library's camera streams to the preview as a built-in does.
- **Costs:**
  - each frame is copied once, from the library's camera's buffer into the host's;
  - each call of a device, and each event, is a JSON round trip;
  - a thread for each timed call, and one for each device's events;
  - a call that outlasts its timeout leaves its thread in the library until it returns, if it ever does, and its buffers kept;
  - a library's device's settings are checked by the library's own check only as the device is made: on a write, the host checks them by their schema alone, as `tetera-ui-api`'s settings take no check of their own;
  - a device's own threads have no host to log through, as no call of the host's is current on them (ADR-0029, rule 14).
- **To watch:**
  - **A call with no timeout** that never returns holds its caller's thread, as a built-in's would: the HAL gives the host nothing to go by.
  - **A device's context is a pointer** the library may use until `close` returns. The glue's lend ends it; a library built without the glue that keeps it past `close` reaches memory the host may have freed.
  - **The grace** is one number for every device: a device that is slow by design should be given longer timeouts by its callers, not a longer grace.

## Alternatives considered

- **A function in the tables for each of a device's calls:** about thirty signatures to pin and to grow, for what one `call` of JSON carries.
- **Every call on its caller's thread,** waited for until it returns: simplest, but a library that never answers a snap would hold the server's thread for good, and the host couldn't say why.
- **Waiting for a late call forever, and failing nothing:** the caller would hang on a library's bug; the server would go on, but its instrument would not.
- **Answering `Timeout` at the timeout, and keeping the device:** the next call would go to a device whose last is still running, in a state nobody knows.
- **The grace on the device's clock:** on a `ManualClock` it would add a waiter of the host's own, which a test's steps would wake as if it were the device's, and a test that stops the clock would never see the net.
- **The library's frames lent to the host, without a copy:** the server may keep a frame for as long as it likes, and the library would have to keep its buffer, or free it under the server; the host owns every buffer instead (ADR-0029, rule 2).
- **A failed device's `Error` told only to those subscribed then,** as the HAL's `Events` tells each subscriber what comes after it: the server's status subscribes once the server has started, after the acquisition has started the camera's stream, so a camera that fails in its first `start` would look healthy.
- **Events through one forwarding thread alone:** an event emitted in a call could reach its proxy after the call returned, where a built-in's is there already; the suites check that `Stopped` is the last event once `stop` returns.
- **A device's waits as JSON calls,** as a run's clock is: a wait can't take the library's own cancel through the JSON, and a reply per thread would need storage for each.
- **The devices made before it lent across:** no library's device needs another's in M2, and lending them is lending the instrument both ways.
