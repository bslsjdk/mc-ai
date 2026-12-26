# mc-ai Runtime SPI (Phase 2)

## Purpose

`mc-ai-runtime-api` is a pure-Java, dependency-free contract between the loader-agnostic mc-ai
modules and a specific game runtime. The first implementation is the Fabric 1.21.1 client adapter
in `mc-ai-client-fabric`.

The SPI covers client lifecycle, world session tracking, dimension changes and a monotonic tick
counter. It does **not** yet cover world snapshots, block access, entity observation, player
input or movement control.

## Modules

| Module | Depends on | Contains |
|---|---|---|
| `mc-ai-api` | nothing | plugin API |
| `mc-ai-core` | `mc-ai-api` | plugin kernel, typed service registry |
| `mc-ai-runtime-api` | nothing | Runtime SPI (this document) |
| `mc-ai-client-fabric` | `mc-ai-api`, `mc-ai-core`, `mc-ai-runtime-api`, Fabric Loader/API, Minecraft | Fabric 1.21.1 client adapter, entrypoint, built-in runtime plugin |

`mc-ai-runtime-api` has no Minecraft, loader, GeoPath3D or third-party dependency, enforced by
`verifyBoundaries` at source, Gradle graph and bytecode level.

## Types

- `RuntimeState` — `CLIENT_STARTING`, `CLIENT_READY`, `IN_WORLD`, `WORLD_DISCONNECTED`,
  `CLIENT_STOPPING`, `CLIENT_STOPPED`, `FAILED`.
- `RuntimeStateMachine` — validates legal transitions; an illegal transition throws
  `IllegalStateException` and leaves the state unchanged.
- `RuntimeEventType` — `STATE_CHANGED`, `SESSION_JOINED`, `SESSION_LEFT`, `DIMENSION_CHANGED`.
- `RuntimeEvent` — immutable record `(sequence, tick, type, previousState, state, dimensionId,
  sessionId, detail)`. `sequence` starts at 1 and increases monotonically; `detail` defaults to
  `""`.
- `RuntimeEventListener` — functional interface `onRuntimeEvent(RuntimeEvent)`.
- `RuntimeEventDispatcher` — copy-on-write listener list; `addListener` is idempotent and rejects
  `null`; `removeListener(null)` is ignored; listener `Throwable`s are isolated and optionally
  reported to an error handler; the handler's own failures are swallowed.
- `RuntimeSnapshot` — immutable record `(state, gameVersion, dimensionId, sessionId, tick,
  eventSequence)`; `inWorld()` is true only for `IN_WORLD`.
- `RuntimeDescriptor` — immutable adapter metadata `(adapterId, displayName, loader,
  loaderVersion, gameVersion, protocolVersion, capabilities)`.
- `RuntimeAdapter` — the service interface: `descriptor()`, `snapshot()`, `addListener`,
  `removeListener`, `listenerCount`.
- `AbstractRuntimeAdapter` — shared pure-Java state machine, tick counter and event dispatch.

## State model

```
CLIENT_STARTING ──▶ CLIENT_READY ──▶ IN_WORLD ──▶ WORLD_DISCONNECTED
       │                  │              │                 │
       ▼                  ▼              ▼                 ▼
     FAILED          CLIENT_STOPPING ◀───┴─────────────────┘
                          │
                          ▼
                    CLIENT_STOPPED
```

- `CLIENT_STARTING -> CLIENT_READY | FAILED`
- `CLIENT_READY -> IN_WORLD | CLIENT_STOPPING | FAILED`
- `IN_WORLD -> WORLD_DISCONNECTED | CLIENT_STOPPING | FAILED`
- `WORLD_DISCONNECTED -> CLIENT_READY | IN_WORLD | CLIENT_STOPPING | FAILED`
- `CLIENT_STOPPING -> CLIENT_STOPPED | FAILED`
- `FAILED -> CLIENT_STOPPING | CLIENT_STOPPED`
- `CLIENT_STOPPED` is terminal.

`joinWorld(dimension)` increments `sessionId`, sets the dimension and emits `STATE_CHANGED`
followed by `SESSION_JOINED`. `leaveWorld()` clears dimension/session and emits `STATE_CHANGED`
followed by `SESSION_LEFT`. `changeDimension(dimension)` keeps the session id and emits
`DIMENSION_CHANGED`. `fail(detail)` is idempotent once failed or stopped. Every transition emits
exactly one `STATE_CHANGED` event (except the two-event join/leave sequences).

## Adapter responsibilities

An adapter must:

1. Translate its loader's real lifecycle into the SPI state machine and emit the events above.
2. Call `tick()` exactly once per client tick, on the client main thread.
3. Only report `IN_WORLD` when a client world/session is actually joined, and only report a
   dimension id that came from the live client world.
4. Keep all SPI mutations on the client main thread. Listeners are invoked synchronously on the
   thread that caused the event, which is the client main thread for every Fabric callback.
5. Be idempotent on repeated stop/shutdown calls and release its resources once.
6. Never expose loader or Minecraft types through the SPI. Loader types stay inside the adapter
   module.

The Fabric adapter (`FabricRuntimeAdapter`) satisfies these rules and adds an idempotent
`shutdown()` which moves any non-terminal state through `CLIENT_STOPPING` to `CLIENT_STOPPED`.

## Plugin integration

`McAiRuntimePlugin` (plugin id `mc-ai-runtime`, capability `RUNTIME_BRIDGE`) is constructed
explicitly by the Fabric entrypoint. On start it registers the `RuntimeAdapter` instance as a
typed service in `PluginContext`; on stop it runs the shutdown action once. Other modules obtain
the adapter generically:

```java
Optional<RuntimeAdapter> adapter = pluginManager.findService(RuntimeAdapter.class);
```

`PluginManager.findService(Class<T>)` is the public, plugin-id-free access point; the service is
visible only while the owning plugin is `STARTED` and is released when it stops or fails. No JAR
scanning, reflection-based plugin discovery or dynamic class loading is involved.

## Fabric 1.21.1 mapping

| Fabric event | SPI call | Log marker |
|---|---|---|
| `ClientModInitializer.onInitializeClient` | create adapter, start plugin, register service | `MC_AI_BOOTSTRAP_STARTED`, `MC_AI_PLUGIN_STARTED` |
| `ClientLifecycleEvents.CLIENT_STARTED` | `clientReady()` | `MC_AI_CLIENT_READY` |
| `ClientTickEvents.END_CLIENT_TICK` | `tick()` | — |
| `ClientPlayConnectionEvents.JOIN` | `worldJoined(dimension)` | `MC_AI_WORLD_JOINED` |
| `ClientPlayConnectionEvents.DISCONNECT` / `ClientWorldEvents.AFTER_CLIENT_WORLD_CHANGE(null)` | `worldLeft()` | `MC_AI_WORLD_LEFT` |
| `ClientWorldEvents.AFTER_CLIENT_WORLD_CHANGE` (different dimension) | `dimensionChanged(dimension)` | `MC_AI_DIMENSION_CHANGED` |
| `ClientLifecycleEvents.CLIENT_STOPPING` | `clientStopping()`, `pluginManager.stopAll()`, `clientStopped()` | `MC_AI_CLIENT_STOPPING`, `MC_AI_PLUGIN_STOPPED`, `MC_AI_CLIENT_STOPPED` |

Bootstrap failures log `MC_AI_BOOTSTRAP_FAILED`, stop already started plugins, shut the adapter
down and rethrow the original failure.

## Threading

- All state mutations and listener callbacks happen on the client main thread.
- `RuntimeSnapshot` is immutable and safe to read from any thread, but represents a point in
  time; it is not a synchronization primitive.
- Listener exceptions never propagate into the game loop; they are isolated by the dispatcher.
- There is no asynchronous executor, background thread or tick scheduling in the SPI.

## Resource release

- `ClientLifecycleEvents.CLIENT_STOPPING` runs a single idempotent shutdown sequence: adapter
  enters `CLIENT_STOPPING`, the plugin manager stops all plugins (the runtime plugin runs its
  shutdown action once), then the adapter enters `CLIENT_STOPPED`.
- Listener lists are copy-on-write and hold no native resources.
- The adapter holds no open files, threads or network connections. The only optional file output
  is the test-mode JSON written on shutdown when `mcai.test=1`.

## Adding another loader

1. Create a new adapter module (for example `mc-ai-client-neoforge`) that depends on
   `mc-ai-runtime-api` and, if it needs the plugin kernel, `mc-ai-core`/`mc-ai-api`.
2. Implement `AbstractRuntimeAdapter` (or `RuntimeAdapter` directly) with loader-specific
   lifecycle hooks mapped as in the table above.
3. Register an explicit plugin that calls `context.registerService(RuntimeAdapter.class, adapter)`.
4. Do not add loader dependencies to `mc-ai-api`, `mc-ai-core` or `mc-ai-runtime-api`; extend
   `verifyBoundaries` so the new module is checked like the Fabric module.
5. The built-in plugin id `mc-ai-runtime` is only used by the Fabric adapter today; a second
   loader should either use its own plugin id or be the only runtime plugin present.

## Non-goals in Phase 2

- World/block/entity access, navigation, movement control, mining, inventory.
- AI inference, MCP, model providers.
- Dynamic plugin loading, signing, permissions or sandboxing.
- GeoPath3D integration.
- Multi-loader support beyond the Fabric adapter.
