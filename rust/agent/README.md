# mcagent-agent

The agent-facing orchestration layer for the Vanilla 1.21.1 Rust client.

This crate depends on the core runtime, independent navigation engine, and the
ClientWorld adapter. It does not own a second packet reader or duplicate player,
inventory, recipe, or world state.

## Current tool surface

- observe: synchronized player status and current navigation task.
- navigate_to: start a route to a feet-block coordinate.
- cancel_navigation: stop the active route.
- select_hotbar_slot: select a vanilla hotbar slot.

The host supplies LLM function calls to AgentSession::call_tool and drives
tick_navigation at the client movement cadence. It must continue calling
next_update on the same session and process returned packets in order. This
preserves vanilla control traffic and lets server position corrections rebase
navigation.

A successful movement update means the client wrote the corresponding vanilla
packet; it is not an acknowledgement that the server accepted it. Corrections,
world changes, and subsequent observations remain authoritative.
