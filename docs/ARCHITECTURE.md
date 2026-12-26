# mc-ai Architecture (Phase 2)

## Scope

Phase 1 established a Java 21 multi-module foundation and a plugin lifecycle kernel.
Phase 2 adds a loader-agnostic Runtime SPI and the first real adapter: a Fabric 1.21.1 client
entrypoint that boots the plugin kernel, provides a `RuntimeAdapter` service and maps real Fabric
client lifecycle events to the runtime state machine.

Phase 2 still does **not** implement world/block/entity access, navigation, movement control,
mining, inventory, AI inference, MCP, dynamic plugin JAR loading or GeoPath3D integration.

## Module dependency graph

```
mc-ai-api          (no dependencies)
      ▲
      │
mc-ai-core ────────▶ mc-ai-api

mc-ai-runtime-api  (no dependencies)

mc-ai-client-fabric ──▶ mc-ai-api, mc-ai-core, mc-ai-runtime-api
      └── Fabric Loom: Minecraft 1.21.1, Yarn 1.21.1+build.3, Fabric Loader 0.18.4,
          Fabric API 0.116.17+1.21.1
```

- `mc-ai-api` contains only pure-Java plugin contracts and value types. It has no dependencies.
- `mc-ai-core` contains the plugin registry, dependency validation/ordering, lifecycle
  management and the typed service registry. Its only implementation dependency is `mc-ai-api`.
- `mc-ai-runtime-api` contains the pure-Java Runtime SPI (`RuntimeAdapter`, state machine,
  events, snapshot, descriptor). It has no dependencies and no loader types.
- `mc-ai-client-fabric` is the only module allowed to reference Minecraft and Fabric types. It
  implements the SPI, owns the Fabric entrypoint and bundles the three pure-Java modules into the
  final mod jar.
- `verifyBoundaries` in the root Gradle build enforces these rules in CI at the Gradle dependency
  graph, source import and compiled-bytecode levels. Pure modules must not reference
  Minecraft/Fabric/Mojang/GeoPath3D; the Fabric module must not reference GeoPath3D or Rust.

## API vs Core vs Runtime SPI responsibilities

| Module | Responsibility |
|---|---|
| `mc-ai-api` | `McAiPlugin`, `PluginDescriptor`, `PluginContext`, `PluginDependency`, `PluginState`, `PluginCapability`, `PluginApiVersion`, `PluginException` and their validation. |
| `mc-ai-core` | Explicit plugin registration, duplicate/descriptor/API checks, dependency graph validation and deterministic ordering, start/stop, state tracking, failure rollback, typed service registry (`registerService`, `findService`). |
| `mc-ai-runtime-api` | `RuntimeState`, `RuntimeStateMachine`, `RuntimeEvent`, `RuntimeEventType`, `RuntimeEventListener`, `RuntimeEventDispatcher`, `RuntimeSnapshot`, `RuntimeDescriptor`, `RuntimeAdapter`, `AbstractRuntimeAdapter`. |
| `mc-ai-client-fabric` | `FabricRuntimeAdapter`, `McAiRuntimePlugin`, `McAiFabricClient` entrypoint, `fabric.mod.json`, Fabric event wiring, test-mode markers/JSON. |

## Plugin lifecycle

States: `REGISTERED -> STARTING -> STARTED -> STOPPING -> STOPPED`, with `FAILED` for a plugin
whose `onStart` or `onStop` threw.

1. `PluginManager.register(plugin, descriptor)` validates the explicitly supplied instance and
   descriptor, rejects duplicate ids and incompatible API versions, and records `REGISTERED`.
2. `resolveOrder()` validates required dependencies (missing required dependency fails), ignores
   missing optional dependencies, adds edges for present optional dependencies, rejects cycles and
   returns a deterministic order.
3. `startAll()` starts plugins in that order. If a plugin throws in `onStart`, it is marked
   `FAILED`, all currently started plugins are stopped in reverse start order, rollback errors are
   attached as suppressed exceptions to the startup `PluginException`, and the original cause is
   preserved.
4. `stopAll()` stops started plugins in reverse start order. Repeated `stopAll()`/`stop()` calls
   are idempotent. A stop exception is preserved, remaining plugins are still stopped, and the
   failing plugin is marked `FAILED`.
5. Service registrations made through `PluginContext.registerService` are typed interface services
   owned by the registering plugin; they are released when that plugin stops or fails.
   `PluginManager.findService(Class<T>)` reads them generically without a plugin id.

## Runtime SPI and Fabric adapter

`mc-ai-runtime-api` is a loader-agnostic contract for client lifecycle, world session tracking,
dimension changes and a monotonic tick counter. `FabricRuntimeAdapter` maps real Fabric client
events to that state machine, and `McAiRuntimePlugin` registers the adapter as a
`RuntimeAdapter` service so other modules can obtain it via
`pluginManager.findService(RuntimeAdapter.class)`.

See `docs/RUNTIME_SPI.md` for the full state table, event semantics, threading rules, shutdown
sequence and the steps for adding another loader adapter.

## Dependency graph and startup order

- Vertices: registered plugin ids. Edges: required dependencies and present optional dependencies.
- Kahn's topological sort with a natural-order `PriorityQueue<String>` selects the next ready
  plugin in lexicographic id order. Independent plugins therefore always start in the same
  deterministic order for the same input.
- Time complexity: O((V + E) log V) because of the priority queue; graph construction and cycle
  detection are O(V + E). Space: O(V + E).
- Required dependency missing: validation error before any plugin starts.
- Optional dependency missing: allowed; if present, it is ordered before the dependent.
- Cycle: validation error listing the remaining cyclic plugin ids; no plugin is started.
- Stop order is the reverse of the actual start order.

## Security boundary

Only program-supplied `McAiPlugin` instances may be registered. The kernel does not scan
directories, load external JARs, create class loaders, execute AI-generated code or treat a class
loader as a sandbox. Dynamic plugin loading, signing, permissions and isolation require a separate
design.

## Fabric 1.21.1 packaging

`mc-ai-client-fabric` uses Fabric Loom 1.14.10 with Gradle 9.9.4. The `jar` task bundles the
compiled classes of `mc-ai-api`, `mc-ai-core` and `mc-ai-runtime-api` into the mod jar before
Loom remaps it, so the final remapped jar is self-contained and does not rely on the development
classpath. `fabric.mod.json` declares a client-only mod (`id: mc-ai`) with entrypoint
`io.mcai.fabric.McAiFabricClient`.

## GeoPath3D boundary

GeoPath3D remains a pure-Java, loader-independent project. It must not depend on Minecraft
classes, Fabric API/Loader, Forge, NeoForge, Quilt or any specific mod loader. Future mc-ai <->
GeoPath3D interaction will use an independent, versioned, loader-independent data contract.

Phase 2 does not modify GeoPath3D, does not add a GeoPath3D dependency, does not copy GeoPath3D
code and does not implement GeoPath3D integration.
