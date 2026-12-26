# mc-ai Architecture (Phase 1)

## Scope

Phase 1 establishes a Java 21 multi-module foundation and a plugin lifecycle kernel. It does not
implement a Minecraft client, loader adapters, world access, navigation, movement control, AI
inference, MCP, dynamic plugin JAR loading or GeoPath3D integration.

## Module dependency graph

```
mc-ai-core  ──depends on──▶  mc-ai-api
mc-ai-api   ──no dependencies──▶ (none)
```

- `mc-ai-api` contains only pure-Java plugin contracts and value types. It does not depend on
  `mc-ai-core` and has no Minecraft, mod-loader, GeoPath3D or third-party runtime dependency.
- `mc-ai-core` contains the plugin registry, dependency validation/ordering and lifecycle
  management. Its only implementation dependency is `mc-ai-api`.
- `verifyBoundaries` in the root Gradle build enforces these rules in CI.

## API vs Core responsibilities

| Module | Responsibility |
|---|---|
| `mc-ai-api` | `McAiPlugin`, `PluginDescriptor`, `PluginContext`, `PluginDependency`, `PluginState`, `PluginCapability`, `PluginApiVersion`, `PluginException` and their validation. |
| `mc-ai-core` | Explicit plugin registration, duplicate/descriptor/API checks, dependency graph validation and deterministic ordering, start/stop, state tracking, failure rollback and typed service registry. |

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

## Security boundary (Phase 1)

Only program-supplied `McAiPlugin` instances may be registered. The kernel does not scan
directories, load external JARs, create class loaders, execute AI-generated code or treat a class
loader as a sandbox. Dynamic plugin loading, signing, permissions and isolation require a separate
design.

## Future Runtime Bridge / SPI and multi-loader adapters

The future direction is an adapter architecture (not implemented in Phase 1):

```
                 mc-ai
                   |
           common API / core services
                   |
          Runtime Bridge / SPI
                   |
       ┌───────────┼───────────┐
   vanilla       Fabric     other loaders
   adapter       adapter      adapter
```

- The common API/core must stay loader-agnostic; Minecraft and loader-specific types must live
  only in dedicated adapter modules added later.
- A Runtime Bridge/SPI will be responsible for translating a loader environment into generic,
  versioned contracts (world snapshots, entity observations, player state, input/control and
  lifecycle events) without leaking loader classes into core.
- Each adapter module is isolated: it may depend on the common API/SPI and its own loader, but
  core and the plugin API must never depend on it.
- These adapters, the SPI and any Minecraft integration are explicitly out of scope for Phase 1.

## Future GeoPath3D boundary

GeoPath3D must remain a pure-Java, loader-independent project. It must not depend on Minecraft
classes, Fabric API/Loader, Forge, NeoForge, Quilt or any specific mod loader. Future mc-ai <->
GeoPath3D interaction will use an independent, versioned, loader-independent data contract.

Phase 1 does not modify GeoPath3D, does not add a GeoPath3D dependency, does not copy GeoPath3D
code and does not implement GeoPath3D integration. This document only records the intended
boundary.
