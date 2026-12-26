# mc-ai

Clean pure-Java mainline for the mc-ai project.

## Status

- This branch (`mc-ai`) is a fresh start with a new root commit; it does not inherit the archived Rust history.
- The previous Rust implementation is preserved on `legacy/rust-backup-20261226` (history HEAD `1b5943d1bc16ed641e60156d4369d94daf7c9dd6`).
- This repository is pure Java: no Rust sources, no Rust subprocess/IPC bridge, no mixed Rust/Java architecture.

## Toolchain

- Java 21 LTS (current stable LTS baseline used by this project)
- Gradle (see `build.gradle` / `settings.gradle`)
- JUnit Jupiter 6.1.3 for tests

## Layout

```
README.md
.gitignore
settings.gradle
build.gradle
src/main/java/    main Java sources
src/test/java/    Java tests
```

## Scope

This initialization contains only the project skeleton and conventions.
Minecraft version, loader adapter, headless runtime, plugin API and GeoPath3D integration are intentionally out of scope for this task and will be designed separately.
