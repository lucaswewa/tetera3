# ADR-0033: The lab's network

- **Status:** Accepted
- **Date:** 2026-12-25
- **Phase:** P2.21

## Context

In M1 the server listened on the laptop's loopback alone, and anyone who reached it could call it (plan Q4). From M2 it listens on the lab's network, with teta-wot's bearer authentication, so that a browser on another machine opens the app and runs the instrument (Checkpoint B's step 5).

What the server stands on:

- **teta-wot v0.2.0** checks credentials on every interaction once a server has a `Security` or an `Authenticator`: every Thing's affordance, route by route, and every route merged into the server, through one layer on them all. It keeps public what describes the server: the Thing Descriptions, `/things/` and `/thing_descriptions/`, discovery, the OpenAPI document and the docs. A WebSocket whose upgrade has no `Authorization` header gives its credentials in its first message, as browsers can't give a WebSocket a header.
- **Every merged route gets the check, whenever it was merged.** The API crates' routes are merged under `/api/v1` (`ThingSet::add_to`), and the app's files at the root after them (P2.00's `assembly::server`). With teta-wot's `Security` alone, the app's page would need the token, and a browser could never load the app that asks for it.
- **An `Authenticator` sees the request, not its connection.** teta-wot serves with axum's `serve`, which gives no peer address, so nothing in the check knows where a call came from.
- **teta-wot's CORS mirrors every origin, with credentials.** Any page a browser opens may call a server that browser can reach, and read the answer.
- **The app is served on the API's origin** (ADR-0015), and P1.10's client reads every stream, the server-sent events among them, through `fetch`, so a header reaches each. Its binary streams are WebSockets (ADR-0022).
- **The server makes a `Network` twice as it starts:** in `listen`, for the address it binds, and in `serve`, for its Things' security (P2.00's notes). Both must give the same.

## Decision

### `[network]`: where the server listens

```toml
[network]
address = "0.0.0.0"   # every IPv4 network the PC is on; the default is 127.0.0.1
token = true          # every caller gives the token: always beyond loopback
```

- **`address`** is an IP address of this PC's, loopback's `127.0.0.1` unless the configuration names another: `0.0.0.0` for every IPv4 network the PC is on, `::` for every IPv6 one (Windows keeps the two apart), or one address of the PC's own. The port stays `[server] port`'s, or the command line's. A name such as `localhost`, or an address with its port, is refused as the configuration is read, saying what to write.
- **`token`** says whether every caller gives the token. Beyond loopback, it is always so, and `token = false` there is refused as the configuration is read: a server on the lab's network asks every caller for the token, as plan Q4 has it, and an error at the start says so better than a server that quietly asks for it all the same. On loopback, the token is asked for only if `token = true`: the tests' servers that need one, P2.21's and P2.22's, ask for it so.
- **Loopback** is `127.0.0.0/8` and `::1`, and either as IPv6 writes an IPv4 address (`::ffff:127.0.0.1`).
- **The address is chosen without binding it** (`Network::address(port)`), so that it is tested without listening anywhere but loopback.

### Loopback needs the token whenever the server has one

The phase was asked to decide whether loopback needs the token. **A server that has a token asks every caller for it, wherever the call comes from, the PC's own loopback included. A server on loopback alone has no token unless its configuration asks for one: M1's default, kept.**

- **Where a call comes from isn't who made it.** Every user signed in to the PC and every program on it reaches loopback. With teta-wot's CORS, so does every page any browser on the PC opens, which can move the stage. The token says who is calling, and the address doesn't.
- **An exemption by address couldn't be made here anyway:** teta-wot's authenticator is given the request and not its connection, as the server is served without the peer's address. It would need teta-wot changed, and the owner's word for it.
- **A proxy on the PC,** such as one that adds TLS, would make every call from the lab look local, and the token would guard nothing.
- **One rule is simpler to use and to test:** the app asks for the token once, on the PC as on another machine, and the browser keeps it (P2.22).
- **A server on loopback alone keeps M1's openness.** The kit's servers, the app's end-to-end tests, and every configuration in `configs/` are unchanged, and P2.22's spec has it that on loopback without a token nothing changes. That leaves M1's exposure on loopback, a page in the PC's browser calling the server, where it was; a configuration closes it with `token = true`.

### The token, in its file in the data root

- **The file is `network\token.txt` in the data root:** `C:\ProgramData\Tetera\network\token.txt` by default. Its folder is the token's own, so that who may read it is decided for it alone, and not for the logs or the datasets beside it.
- **Made on the first start that needs one:** 16 bytes from the system's random numbers (`getrandom`, which on Windows asks `ProcessPrng`), written as 32 lowercase hexadecimal digits. That is 128 bits: at a million guesses a second over the network, finding it would take about 10²⁵ years. It is short enough to read and type once. The file is made with `create_new`, so that a start never writes over a file that is there. A file half written is removed.
- **Read on every start after, and never written again.** So the token outlives restarts and upgrades, and a browser given it once goes on working. Deleting the file changes the token: the next start that needs one makes another, and each browser is asked again.
- **An administrator may write their own** into the file, on one line, if a header can carry it, in RFC 6750's characters (letters, digits, `-`, `.`, `_`, `~`, `+` and `/`, with `=` only at its end), with 16 characters or more. The spaces and line ends around it, and a UTF-8 mark before it, as Notepad may write, are passed over.
- **A file that won't do refuses the start,** naming the file and what is wrong, and saying that deleting it makes another. It is never replaced, as an administrator may have written it on purpose. A file that won't open, for the account the server runs as, refuses the start the same way.
- **The token is never logged.** The server says where the file is when it makes one, and when it serves with it, never what the file holds; a `Token` prints as `Token(..)`.

### Who may read it: the folder, restricted on every start

- **The server restricts the token's folder itself, on every start that keeps a token there, before it reads or writes the token,** with Windows' own `icacls`, run by its full path from the system folder, as `tetera-api-system` runs `reg` (P1.18). It adds no dependency, and the server keeps no unsafe code. The server restricting it, rather than an installer alone, holds wherever the data root is and whoever starts the server: the service, an administrator, or a user at a console, as the tests and Checkpoint B start it.
- **The folder inherits nothing from the data root,** which in `C:\ProgramData` lets every user of the PC read what it holds. It grants full control, inherited by what it holds, to three alone, each named by its SID, as Windows translates the accounts' names into its own language:
  - **LocalSystem,** `S-1-5-18`, which the service runs as (Q5);
  - **the administrators,** `S-1-5-32-544`, who read the token to give it to whoever opens the app;
  - **the owner** of the folder and of the file, `OWNER RIGHTS`, `S-1-3-4`.
- **Why OWNER RIGHTS:** the account that runs the server must read the token it made, and it isn't always LocalSystem or an elevated administrator. A user at a console that isn't elevated is neither, as Windows leaves their membership of the administrators out until they elevate. Naming their account would need the server to look up its own SID, through another program or a Windows call the crate doesn't make. OWNER RIGHTS names whoever owns the folder and the file, which is the account that made them: the server's own, on the start that made the token. It gives an owner nothing they couldn't take, as an owner may always change an object's permissions.
- **If `icacls` fails, the server keeps no token there and doesn't start:** it writes no token into the folder and reads none from it, and the start is refused in `icacls`'s own words, with its exit code. It is never a warning. As the folder is restricted before the file is made, the token is never readable by another account, even for a moment.
- **Restricted again on every start,** the folder sheds what it inherits again, if a repair reset it to the data root's permissions, and gets back the three's grants. A token written into it by hand is restricted as one the server made. A grant given to another account on the folder itself stays: it is an administrator's to give.
- **What it doesn't cover: another user of the PC who makes `network\` in the data root before the server first runs, and plants a token there.** They own that folder, so OWNER RIGHTS, and an owner's right to change permissions, keep it theirs: they can read the token, or put in their own, which the server then reads as an administrator's. P2.15's installer closes that when it restricts the data root, as its spec says, so that no ordinary user may make anything in it. P2.21's notes say what the installer keeps for `network\`. Nor do the folder's permissions keep the token from a backup operator, whom Windows lets past them, or in a copy of the data root that leaves them behind.

### What the token guards

- **teta-wot's bearer `Security`, in an `Authenticator` of the server's own** (`network::Bearer`), which lets the app's files through, as anyone's, and asks the token of every other request teta-wot asks it about.
- **The app's files are three routes:** its page, at `/` and `/index.html`, and its assets, under `/assets/` (`web::routes`). The rule names them, rather than all that is outside `/api/v1`, so that a route added at the root later needs the token until it is named public.
- **So the token guards every Thing's affordance and every route the API crates merge,** all under `/api/v1`: reading and writing properties, observing them by server-sent events or a WebSocket, invoking, listing and cancelling actions, streams, downloads, and the crates' own routes, such as a dataset's files (P1.19) and the log's (P1.21).
- **teta-wot keeps public, as ever,** the Thing Descriptions, discovery, the OpenAPI document and the docs, so that a client can learn what to send.
- **Both teta-wot's `Security` and the authenticator are set.** teta-wot checks every call with the authenticator alone once one is set, and describes its scheme in the Thing Descriptions (`security: bearer_sc`, in the `Authorization` header); its OpenAPI document describes `Security`'s alone. So `/openapi.json` says each operation needs the bearer token too, and Swagger UI at `/docs` offers to give it.
- **A call without the token, or with a wrong one, is answered `401`,** with `WWW-Authenticate: Bearer realm="teta-wot"` and FastAPI's body, `{"detail": "Not authenticated"}`, as teta-wot answers in its `tetathing` profile. The token is compared without stopping at the first difference, and the scheme's name in any case.
- **A WebSocket gives the token in its first message,** `{"authorization": "Bearer <token>"}`, as teta-wot's do: the observation WebSocket and the binary streams. A wrong one, or none within teta-wot's 10 seconds, closes the socket with 1008, a policy violation. A client that can give the upgrade a header, as a Rust one can, gives it there, and is checked as any call is.

### Made twice, the same both times

`Network::new(settings, folders)` refuses settings that would put the server on the lab's network without the token, restricts the token's folder, reads the token's file if it is there, and makes it if it isn't. In `listen` it makes the file, if it must, before the port is bound; in `serve` it reads it. So both have the same token, and `serve`'s signature, which the server's tests call, is P2.00's. `Network::default()` is M1's: loopback, and no token.

## Consequences

- **For P2.22, the app's client:**
  - Every call gives `Authorization: Bearer <token>`, its streams through `fetch` among them. A binary stream's WebSocket sends `{"authorization": "Bearer <token>"}` as its first message, before its parameters.
  - A `401`, with `WWW-Authenticate: Bearer`, asks for the token; a socket closed with 1008 means the same.
  - Whether a server asks for a token is in every Thing Description, which anyone may read: `security` is `bearer_sc` when it does, and `no_security` when it doesn't. A client that keeps a token from before sends a socket's first message only when the server asks for one, as a server without a token would read it as the stream's parameters.
  - The app's page and assets load without the token, so the sign-in dialog can show.
- **For P2.15, the service:** it runs as LocalSystem, which the folder grants. Its installer, restricting the data root as its spec says, is what keeps another user from making `network\` before the service first starts, and so closes what the server's restriction doesn't. P2.21's notes list what it keeps for `network\`. The first start that needs a token makes it, as the service or in the console.
- **For Checkpoint B's step 5 (P2.19):**
  - `configs/lab.toml` names `[network] address = "0.0.0.0"`.
  - An administrator reads the token in `network\token.txt` in its data root, and gives it to the browser that opens `http://<the laptop's address>:5000/`.
  - The listening line then says `http://0.0.0.0:5000`, which is where the server listens, and not an address to open.
- **Windows Firewall:** the first time `tetera-server` listens beyond loopback in a console, Windows asks whether to allow it on private or public networks; a service is asked nothing, and its port stays closed to the lab until a rule opens it. Either changes the machine's settings, so each is the owner's to allow.
- **The token travels in clear over HTTP,** as teta-wot's guide warns: anyone who can watch the lab's network can read it, and then call. TLS, through teta-wot's `tls` feature, is a new kind of dependency, and the owner's to want.
- **One token for the instrument:** whoever has it may do anything the API does. Users and their rights would be an authorizer of teta-wot's, and are no phase's yet.
- **`--emit-api` writes the document without the scheme,** as it is made from `assembly::http_options()`, without the server's security. `npm run gen` needs only the document's paths and types, which are the same.
- **The token is asked for by the configuration, not found:** a server whose `[network]` doesn't ask for one never makes the file, and one that asks for one reads the file that is there, whoever made it.

## Alternatives considered

- **Loopback let through without the token,** for the PC's own browser: every user and program on the PC, and every page its browsers open, would have the instrument, and teta-wot can't tell where a call came from.
- **teta-wot's `Security` alone:** the app's page and assets would need the token, and no browser could load the app.
- **An `Authorizer` to let the app's files through:** teta-wot asks the authorizer only after the authenticator has said who called, and a call without the token is refused with `401` before it; an authorizer can only refuse, with `403`.
- **Everything outside `/api/v1` public:** what a later phase adds at the root would be public unseen. Naming the app's three routes keeps the default closed.
- **The token in the configuration file:** configurations are copied, shared, and kept in `configs/`, and teta-wot's own configuration names an environment variable rather than hold a secret. **In an environment variable,** teta-wot's `token_env`: the service's environment is in the registry, harder to read, to change, and to keep from other users than a file is, and each test's server would need its own.
- **HTTP Basic,** which teta-wot has, and which a browser asks for and then sends itself, even to WebSockets: plan Q4 names bearer authentication; the browser's own dialog can't be styled, and its credentials stay until the browser closes, so the app couldn't sign out; and P1.10's client already gives a header to every stream.
- **A UUID for the token,** as teta-wot's `bearer-security` example makes one: the server doesn't depend on `uuid`, and a version 4 UUID is 122 random bits in 36 characters, where `getrandom`, in the root for this, gives 128 in 32.
- **The token's folder restricted by P2.15's installer alone:** a server started in the console, as the tests and Checkpoint B start it, would keep the token where any user could read it, in `C:\ProgramData\Tetera` without the installer. The server restricting it guards it however the server is started.
- **The folder restricted only as the token is made:** a token written by hand, or a folder a repair reset, would stay as readable as the data root.
- **CREATOR OWNER, `S-1-3-0`, in OWNER RIGHTS' place:** it grants the maker of each file that file, and nothing on the folder itself, where a server at a console that isn't elevated must make the file. **The server's own SID, looked up as it starts:** another program to run, or a Windows call, for an account OWNER RIGHTS names without looking.
- **The ACL set through Windows' own calls,** `SetNamedSecurityInfoW` and the like: unsafe code, which `tetera-server` may not have, and `windows-sys` beside it, for what `icacls` does in one call.
- **A token for each start, printed at the console,** as Jupyter does: a browser would be asked again at each restart, and a service has no console to print it on.
