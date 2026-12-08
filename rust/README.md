# mcagent-core (Rust)

This crate is the Rust-first runtime being built alongside the original Python
reference implementation. The Python package is intentionally retained during
migration: it is a behavioural oracle, not a long-term dependency of the Rust
core.

## Initial design constraints

- Protocol input is parsed through borrowed slices where possible.
- Uncompressed frames should share the receive-buffer allocation through
  `BytesMut::split_to().freeze()`; compressed packets allocate only the
  bounded decompression output.
- Frame size and inflated size are independently capped.
- TCP reads are incremental: split prefixes, split bodies, and coalesced frames
  are all valid.
- The next layer will use a single socket reader and a bounded packet channel,
  so backpressure is explicit rather than silently growing memory.
- Packet schema loading is separated from hot-path packet decoding. JSON
  schemas are compiled into lookup tables once at startup.

## Development

```sh
cargo test --manifest-path rust/Cargo.toml
cargo clippy --manifest-path rust/Cargo.toml --all-targets -- -D warnings
```

The first milestone implements protocol primitives and framing only. It does
not claim a complete Rust client or live-server compatibility yet.
