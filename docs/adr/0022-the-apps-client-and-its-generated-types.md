# ADR-0022: The app's client and its generated types

- **Status:** Proposed
- **Date:** 2026-12-22
- **Phase:** P1.10

## Context

The app reaches the instrument through the service's API alone: teta-wot's Things, under `/api/v1` (ADR-0015, ADR-0021). Each Thing has a description with forms and links, for:
- its properties, read and written, and observed over server-sent events;
- its actions, invoked, their invocations polled and cancelled;
- its events, over server-sent events;
- its MJPEG streams, and its binary WebSocket streams.

teta-wot's own pages, `/docs`, `/redoc`, `/openapi.json` and `/.well-known/wot`, stay at the root.

microscope's client is the model: `web/src/api/{wot,things}`, its live streams and its connection's store. So are Tetera's typed client and live properties (Tetera's ADR-0039). Three things shape what changes here:

- **A browser holds six HTTP/1.1 connections per origin.** The service on 127.0.0.1 speaks HTTP/1.1, as browsers speak HTTP/2 only over TLS. Each open stream, SSE or MJPEG, takes one of the six for as long as it is open, and the page's requests share what is left.
- **The OpenAPI document holds the Things.** Their schemas are named `{thing}_{name}_value`, `_input`, `_output` and `_data`, and `npm run gen` makes `schema.d.ts` from it (ADR-0015). A name read from a schema's name alone can be another Thing's.
- **The shell shows the connection** as connected, reconnecting or lost (P1.11).

## Decision

### Where the URLs come from

- **The client's root is `/api/v1/` on the page's origin.** Every URL of a Thing comes from its description's forms and links, resolved against that root. The description's `base` is never used: it follows the `Host` the service was asked under, which a proxy may change.
- **Built by hand,** as no form says them:
  - `thing_descriptions/` and `things/`, where the descriptions are found;
  - `action_invocations/{id}`, for a description without the form that queries an invocation;
  - a property's `…/reset`, which teta-wot serves without a form.
- **An invocation's `href` isn't followed:** the record's follows the `Host` too.

### Requests and their failures

- **A request is `fetch` with a time limit,** 10 s unless the caller gives another, and the caller's `AbortSignal`.
- **Every failure is an `ApiError` of a kind:**

  | Kind | When |
  |---|---|
  | network | no answer |
  | timeout | no answer within the limit |
  | aborted | its caller gave it up |
  | invalid | 422, with the fields refused and why |
  | refused | another 4xx |
  | busy | 409 for the instrument's lock, or an action that ended for it |
  | server | 5xx, or a body that isn't what its type says |
  | failed | an action that ended in an error |
  | cancelled | an action that was cancelled |

- **Its `reason` is ADR-0021's kind.** It is read from the word that leads the problem's detail, as in `busy: …`; else from the anchor of a route's problem type, as in `…#busy`; else from teta-wot's own titles, `GlobalLockBusyError` and `InvocationCancelledError`.
- **Network, timeout and server are transient.** The client tells its listeners of each transient failure, and the connection is one of them.

### Streams

- **Server-sent events go through `fetch`,** with a parser of their own, not through `EventSource`. So the client sets their headers, as M2's authentication will need, and decides how long an answer may take and how long to wait before trying again.
- **A stream that breaks, or whose answer is transient, is followed again after a wait.** The wait is 250 ms, doubling to 5 s, and the first again after a stream that stayed open 5 s. An answer that trying again won't change, a 4xx, ends it.
- **The time limit holds a stream's headers only.** Its body runs as long as the stream does.
- **`wake()` cuts every wait short.** The connection calls it when contact is made again, so the streams open at once.

### The six connections

- **One stream of changes per Thing, shared.** Every observed property of a Thing is kept by its `observeallproperties` stream, open while one of them is followed, and the client tells each follower its own property's values.
- **One stream of events per Thing,** its `subscribeallevents`, open while one of its events is listened to.
- **A shared stream stays open 1 s after its last follower leaves,** so a page that is mounted again doesn't open it again.
- **One request per MJPEG stream, whatever its viewers.** Each frame is decoded once, the newest frame wins, and at most 30 are shown a second.
- **A shared stream the service refused is let go at once,** an MJPEG stream as a stream of events, so the next follower asks again.

A page that shows the stage's and the camera's properties and the camera's preview holds three streams, and its requests have the other three. If a page ever needs more, the way out is teta-wot's WebSocket per Thing, `{thing}/ws`: it observes properties and subscribes to events over one socket, which doesn't count against the six.

### Actions

- **An action is posted with its input:** `{}` when it takes an object and is given none.
- **Its invocation is then polled at its form's address:** first after 50 ms, then each wait half as long again, to 1 s.
  - A poll with no answer, or a 5xx, is tried again at the next wait.
  - A 404 ends it: the service no longer keeps it.
- **`run()` answers the output.** Given up by its signal, it cancels the invocation, unless a last look finds that it has ended.
- **Cancelling is a DELETE.** teta-wot's 503, for an invocation that has ended, and its 404, for one it doesn't keep, both mean there is nothing to cancel.

### Binary streams

- **A binary stream is a WebSocket at its link's address,** whose messages are array buffers.
- **Its parameters are sent as JSON each time it opens,** as the service forgets them. A refusal, `{"error": …}`, is told, and changes nothing.
- **A socket that closes is opened again** after 250 ms, doubling to 5 s. The wait is the first again once a message comes.

### The connection

- **Its states are connecting, connected, reconnecting and lost.** It is connecting until the first contact.
- **Contact is reading the descriptions,** within 5 s.
- **Then a heartbeat every 2 s reads the list of Things,** within 2 s. If the list's names have changed, the descriptions are read again.
- **A failed heartbeat is a break.** While connected, a call that fails transiently, or a stream that breaks, brings the heartbeat forward.
- **After a break the connection is reconnecting.** Contact is tried at once, then after 250 ms, doubling to 4 s. The calls and streams that fail meanwhile don't hurry it: a page with many streams would otherwise try contact many times a second.
- **It is lost 5 s after the last contact.**
- **Contact made again reads the descriptions again,** as a service that restarted may serve other Things, and wakes the client's streams.
- **The shell shows connecting as connected,** so that nothing shows during the first contact. If none is made, lost shows 5 s later.

### The Things in the app

- **`useConnectionStore`, a Pinia store, holds the client and the connection,** started once. The app may provide a client of its own under `CLIENT`; tests provide one with a fake `fetch`.
- **`useThingsStore` keeps a `LiveThing` for each Thing in use, after Tetera's live Things:**
  - an observed property is kept by its Thing's stream, read as the stream opens, and read again 250 ms after a burst, in case the last value was dropped;
  - any other property is polled, every 1 s unless a follower asks for another interval, and read again after its Thing's events, at most every 250 ms;
  - a value written shows at once, and the property is read back once the service has taken it;
  - a value is stale 5 s after nothing last confirmed it;
  - nothing is polled while the connection is away. Once it is back, what is polled is read at once, and so is what the stream keeps if the stream opened meanwhile: after a restart, either may come back first, and teta-wot sends no first value.
- **`useProperty`, `useEvents` and `useThing` follow while the calling scope lasts.**

### The typed facades

- **`TypedThing<'stage'>` takes its names and types from `schema.d.ts`.**
- **A name counts only where the document has its path,** `…/{thing}/{name}`. Otherwise `camera_stage_mapping_x_value` would read as `camera`'s `stage_mapping_x`.
- **A property can be written where its path has a PUT,** and reset where its path's `/reset` is in the document.
- **An input can be left out** where it is `null`, or where nothing in it is required.
- **The facades are generic over the document,** so their tests hold the types to a fixture of it.

### The dev server and the end-to-end tests

- **Vite's dev server sends the API and teta-wot's pages on to the service:** `/api/`, its WebSockets too, `/openapi.json`, `/docs`, `/redoc` and `/.well-known/wot`. The service is on 127.0.0.1:5000, or where `TETERA_SERVICE` says.
- **In the end-to-end tests, each test that needs the service starts its own** (`e2e/api/service.ts`):
  - it runs tetera-server on a port the system picks, with its data in a folder of its own;
  - it names that port in the cookie `tetera-service`, and the dev server, run with `TETERA_E2E=1`, sends that test's requests to it;
  - without the cookie, the dev server answers 502 at once.

  So tests that run side by side never meet, and none reaches a service the owner runs on 5000.

## Consequences

- **Every stream and timer is the client's own,** so the unit tests drive them with fake timers and a fake `fetch`. The fake is `testing.ts`, a fake teta-wot that follows its wire rules.
- **A page holds at most two streams for a Thing,** its changes and its events, besides each MJPEG stream it shows.
- **The shell provides the connection's shown state as its `CONNECTION`.**
- **The typed facades follow the devices configured** (ADR-0015). A Thing missing from the document has no typed facade; `ConsumedThing` and `LiveThing` work from its description at run time all the same.
- **An event carries no time:** teta-wot's server-sent events have none, so a `ThingEvent` is its name and its data.
- **The end-to-end tests that need the service need the server built,** as `npm run gen` builds it.
- **openapi-fetch isn't used.** The forms and the generated schemas cover the API, so the dependency P0.03 added may go.

## Alternatives considered

- **`EventSource`.** It sends no headers of the client's, it retries in its own time, without a backoff or a time limit, and it can't be told the service is back.
- **openapi-fetch over the generated paths.** The forms already give the paths, and the facades type each call by its Thing's names: two ways to one URL.
- **A stream per observed property,** as microscope's. Each would hold one of the six connections, and a page with a few would starve its own requests.
- **The WebSocket per Thing for everything.** It needs none of the six, but it is a second way to observe before any page needs it. It is kept as the way out.
- **A route of its own for the heartbeat.** The list of Things is small, and it is the API itself.
- **The description's `base`.** Through a proxy that changes the origin, it would point the page at the service's own address, which the page may not reach.
- **One service for all the end-to-end tests,** started with the dev server. The test that stops it would stop it under the others.
