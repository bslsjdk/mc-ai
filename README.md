# mc-ai

Clean pure-Java mainline for the mc-ai project.

## Status

Phase 1: Java 21 multi-module project foundation and plugin kernel.

- This branch (`mc-ai`) is a fresh root commit; it does not inherit the archived Rust history.
- The previous Rust implementation is preserved on `legacy/rust-backup-20261226`
  (history HEAD `1b5943d1bc16ed641e60156d4369d94daf7c9dd6`).
- This repository is pure Java: no Rust sources, no Rust subprocess/IPC bridge, no mixed
  Rust/Java architecture.
- Phase 1 does **not** implement a Minecraft client, loader adapters, world access, navigation,
  AI inference, MCP, or dynamic plugin JAR loading. A successful build only means the Java
  foundation and plugin kernel work.

## Toolchain

- Java 21 LTS
- Gradle Wrapper (pinned Gradle 9.9.4, committed under `gradle/wrapper/`)
- JUnit Jupiter 6.1.3
- GitHub Actions (`.github/workflows/ci.yml`)

## Modules

```
mc-ai-api/    pure-Java plugin API (no dependencies)
mc-ai-core/   plugin registry, dependency graph and lifecycle kernel (depends only on mc-ai-api)
docs/         architecture and plugin API documentation
```

## Build and test

The wrapper is committed; no local Gradle installation is required.

```bash
./gradlew --version
./gradlew clean build
./gradlew test
./gradlew verifyBoundaries
```

`build` compiles with `-Xlint:all -Werror` and runs the full JUnit suite. `verifyBoundaries`
checks that the API has no dependencies, core depends only on the API, no module references
Minecraft/loaders/GeoPath3D/Rust, and no Rust files remain in the Java mainline.

## Documentation

- `docs/ARCHITECTURE.md` — module boundaries, lifecycle, future Runtime Bridge / SPI, multi-loader
  isolation and the future GeoPath3D pure-Java contract.
- `docs/PLUGIN_API.md` — how to define, register and manage plugins.
