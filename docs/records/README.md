# Development records

These records are maintained on the active `mc-ai` branch alongside the code.
GitHub is the source of truth for current implementation state.

- [HANDOVER.md](HANDOVER.md): current repository state, merged milestones, CI evidence, concurrent-agent status, known limits, and next executable tasks.
- [PROTOCOL-NOTES.md](PROTOCOL-NOTES.md): historical 1.21.1 protocol findings transferred from Qoder's records branch. Each finding keeps its original evidence tag; re-check version-sensitive assumptions before changing protocol code.

## Update discipline

1. At the start of a session, inspect the current `mc-ai` head, recent commits, open PRs, feature branches, and Actions.
2. Keep each functional change independently reviewable and merge it once its exact head has passed the required tests.
3. Preserve parallel-agent work. Before writing a file, fetch its current blob SHA and update only against that version.
4. Record exact commit SHAs, test outcomes, remaining limitations, and the next concrete action after each milestone.
5. Distinguish unit tests, Clippy, Rust live-server integration, and Python reference probes. Never report one as evidence for another.
6. Do not mark a feature fully Vanilla-equivalent when it deliberately fails closed for unmodelled states.
