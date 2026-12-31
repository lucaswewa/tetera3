# ADR-0022: The app's client and its generated types

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P1.10
- **Amended:** 2026-12-30, by P3.15. A Thing's changes and events are followed over its own socket, `{thing}/ws`, where its description gives one, as two tabs on Control needed more than the six connections in Checkpoint C; the streams of events stay for a description that gives none ([The six connections](#the-six-connections))

## Context

The app reaches the instrument through the service's API alone: teta-wot's Things, under `/api/v1` (ADR-0015, ADR-0021). Each Thing has a description with forms and links, for:
- its properties, read and written, and observed over server-sent events or the Thing's own WebSocket;
- its actions, invoked, their invocations polled and cancelled;
- its events, over server-sent events or the Thing's own WebSocket;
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
- **A stream that breaks, or whose answer is transient, is followed again after a wait.** The wait is 250 ms, doubling to 5 s, and the first again after a stream that stayed open 5 s. An answer that trying again won't change, a 4xx, ends it. A Thing's socket is opened again the same way.
- **The time limit holds a stream's headers only.** Its body runs as long as the stream does.
- **`wake()` cuts every wait short.** The connection calls it when contact is made again, so the streams and the Things' sockets open at once.

### The six connections

- **A Thing's own socket, where its description gives one** (P3.15). teta-wot's `{thing}/ws` is a form of each observable property, for `observeproperty`, and of each event, for `subscribeevent`. Every observed property and every event of the Thing that a page follows goes over it: one socket per Thing, shared by all its followers, and none of the six connections.
  - **What is followed is asked for** as each follower comes: `addPropertyObservation` or `addEventSubscription`, one name per message, each once per opening, and all of them again at each opening, as the service forgets them.
  - **teta-wot gives the socket one subscription,** which each name widens and none narrows. What no one follows any more is still sent, and let go, until the socket closes.
  - **A follower is told the socket is open** once what it follows has been asked for, as teta-wot doesn't say when it has taken it. A value that changes in that moment, after the follower read it and before the service took the name, isn't told until it changes again. A stream's answer came after its subscription, so a stream had no such moment. The Rust client's `settled` probe, a name no affordance has, which the service refuses once it has taken all asked before, would close it, at the cost of an error in the service's log at every opening; it isn't used.
  - **A name refused,** one the Thing lacks or can't observe, is let go. A follower left with nothing to follow is ended, as one refused a stream with a 4xx.
  - **Its URL is its form's path on the client's root's origin,** as teta-wot writes the host the service was asked under, as for `base`.
  - **It is opened again as a stream is:** after 250 ms, doubling to 5 s, and the first wait again after it stayed open 5 s. `wake()` cuts the wait short. Each break is told to its followers and to the client's trouble listeners.
  - **The token is its first message,** as a binary stream's is (ADR-0033). A socket closed with 1008 opens again once the token is given, and one that gave it closes as the browser signs out, to open again with the next.
- **Where a description gives no socket, one stream of changes per Thing, shared.** Every observed property of a Thing is kept by its `observeallproperties` stream, open while one of them is followed, and the client tells each follower its own property's values. The app's test services serve these alone.
- **And one stream of events per Thing,** its `subscribeallevents`, open while one of its events is listened to.
- **A shared stream or socket stays open 1 s after its last follower leaves,** so a page that is mounted again doesn't open it again.
- **One request per MJPEG stream, whatever its viewers.** Each frame is decoded once, the newest frame wins, and at most 30 are shown a second.
- **A shared stream the service refused is let go at once,** an MJPEG stream as a stream of events, so the next follower asks again.
- **The client says how many of the six its streams hold,** as `openStreams`, and how many Things' sockets it has open, as `openSockets`.

Checkpoint C found that streams alone weren't enough (P3.11's notes). Control follows four Things: the stage's and the light's changes, and the camera's and the preview's events. Settings › Camera follows four too. So two tabs on Control needed eight of the six connections, and both said they had lost the connection. Over the Things' sockets a page on Control holds no stream, and its requests have all six. Two pages on Control in one browser each move the stage and see it move (P3.15's end-to-end test).

**What the service drops.** teta-wot's broker gives each subscription room for 5 messages, and drops what doesn't fit, with a warning. A socket's one subscription carries its Thing's changes and its events together, where two streams carried them apart.
- **The stage's burst is four:** its position, its state and whether it moves, and its arrival as it stops. While it moves, its position comes each time the service reads it, every 20 ms.
- **At Control's busiest,** the stage held on to 2,000 µm was told 55 messages in one run and 46 in another. The camera configured 30 times, back to back, was told 30. The service dropped none (P3.15's notes).
- **A burst is still read again 250 ms after it ends,** in case its last value was dropped.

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
- **A failed heartbeat is a break.** While connected, a call that fails transiently, or a stream or socket that breaks, brings the heartbeat forward.
- **After a break the connection is reconnecting.** Contact is tried at once, then after 250 ms, doubling to 4 s. The calls and streams that fail meanwhile don't hurry it: a page with many streams would otherwise try contact many times a second.
- **It is lost 5 s after the last contact.**
- **Contact made again reads the descriptions again,** as a service that restarted may serve other Things, and wakes the client's streams and sockets.
- **The shell shows connecting as connected,** so that nothing shows during the first contact. If none is made, lost shows 5 s later.

### The Things in the app

- **`useConnectionStore`, a Pinia store, holds the client and the connection,** started once. The app may provide a client of its own under `CLIENT`; tests provide one with a fake `fetch`.
- **`useThingsStore` keeps a `LiveThing` for each Thing in use, after Tetera's live Things:**
  - an observed property is kept by its Thing's socket, or else its stream, read as that opens, and read again 250 ms after a burst, in case the last value was dropped;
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
- **A page holds no stream for a Thing whose description gives its socket,** and at most two for one that gives none, its changes and its events, besides each MJPEG stream it shows.
- **Through the dev server, a stream outlives its service.** Vite's proxy ends no answer whose head it has sent when its service goes away, so a stream of events stays open, silent, after its service has stopped, and isn't followed again. This is what wave 3 found of the camera's events after a restart (P3.09's notes). The proxy closes a socket whose service goes, so a page kept loaded across a restart follows every Thing again over its socket (P3.15). Served by the service itself, a stream breaks as its connection closes.
- **The shell provides the connection's shown state as its `CONNECTION`.**
- **The typed facades follow the devices configured** (ADR-0015). A Thing missing from the document has no typed facade; `ConsumedThing` and `LiveThing` work from its description at run time all the same.
- **An event carries no time:** teta-wot's server-sent events have none, and the socket's timestamp is let go, so a `ThingEvent` is its name and its data.
- **The end-to-end tests that need the service need the server built,** as `npm run gen` builds it.
- **openapi-fetch isn't used.** The forms and the generated schemas cover the API, so the dependency P0.03 added may go.

## Alternatives considered

- **`EventSource`.** It sends no headers of the client's, it retries in its own time, without a backoff or a time limit, and it can't be told the service is back.
- **openapi-fetch over the generated paths.** The forms already give the paths, and the facades type each call by its Thing's names: two ways to one URL.
- **A stream per observed property,** as microscope's. Each would hold one of the six connections, and a page with a few would starve its own requests.
- **The WebSocket per Thing for everything.** It needs none of the six, but it was a second way to observe before any page needed it, and was kept as the way out. P3.15 took it for every Thing whose description gives it, once two tabs on Control needed more than six.
- **HTTP/2,** whose one connection would carry every stream. Browsers speak it only over TLS, which the service on 127.0.0.1 doesn't serve, as the context says.
- **Fewer streams on Control.** A page that follows more Things, or a second tab, would meet the limit again (P0.01's notes, "P3.14 and P3.15: what Checkpoint C found").
- **One stream for all of a page's events.** teta-wot serves none across Things, and a page would still hold one of the six for it.
- **A Thing's socket built on the binary streams' code,** `binary.ts`, which the live image's socket is built on. A binary stream's messages are frames, and its parameters are sent whole at each opening; a Thing's are teta-wot's, asked for name by name and told to each follower by name. What the two share is the client's already: the token's first message and its refusal, `Token`'s `firstMessage` and `refused`, and the waits, in `retry.ts`.
- **A route of its own for the heartbeat.** The list of Things is small, and it is the API itself.
- **The description's `base`.** Through a proxy that changes the origin, it would point the page at the service's own address, which the page may not reach.
- **One service for all the end-to-end tests,** started with the dev server. The test that stops it would stop it under the others.
