package io.mcai.bridge.protocol;

import com.google.gson.JsonObject;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Locale;

/**
 * Small control-process probe: connects to the agent endpoint, authenticates, verifies ping/pong,
 * waits until the player is in game, sends forward input for 40 ticks, releases it and checks that
 * the real player position moved horizontally.
 */
public final class BridgeProbe {
    private BridgeProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) {
                System.exit(code);
            }
        } catch (Exception e) {
            System.err.println("BRIDGE_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) {
            throw new IllegalArgumentException("usage: BridgeProbe <endpoint.json> [timeoutSeconds]");
        }
        Path endpointFile = Path.of(args[0]);
        long deadline = System.currentTimeMillis()
                + (args.length > 1 ? Long.parseLong(args[1]) : 120) * 1000L;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > deadline) {
                throw new IOException("endpoint file not found: " + endpointFile);
            }
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        System.out.println("BRIDGE_PROBE_ENDPOINT port=" + endpoint.port() + " pid=" + endpoint.pid());
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("BRIDGE_PROBE_HELLO " + client.hello());
            client.send(BridgeClient.ping("p1"));
            boolean pong = false;
            int eligible = 0;
            int movedTicks = 0;
            PlayerState start = null;
            PlayerState end = null;
            while (System.currentTimeMillis() < deadline) {
                JsonObject message = client.read();
                if (message == null) {
                    throw new IOException("bridge closed");
                }
                String type = message.has("type") ? message.get("type").getAsString() : "";
                switch (type) {
                    case "pong" -> {
                        pong = true;
                        System.out.println("BRIDGE_PROBE_PONG");
                    }
                    case "player_state" -> {
                        PlayerState state = PlayerState.from(message);
                        if (start == null) {
                            if (state.onGround()) {
                                eligible++;
                                if (eligible >= 10) {
                                    start = state;
                                    client.send(BridgeClient.setInput(1.0, 0.0, false));
                                    System.out.println("BRIDGE_PROBE_INPUT_ON tick=" + state.tick());
                                }
                            }
                        } else if (movedTicks < 40) {
                            movedTicks++;
                            if (movedTicks >= 40) {
                                client.send(BridgeClient.releaseInput());
                                end = state;
                                System.out.println("BRIDGE_PROBE_INPUT_OFF tick=" + state.tick());
                                break;
                            }
                            // Keep the input command flowing so it takes effect once the loading screen closes.
                            client.send(BridgeClient.setInput(1.0, 0.0, false));
                        }
                    }
                    default -> {
                    }
                }
                if (end != null) {
                    break;
                }
            }
            if (!pong || start == null || end == null) {
                System.err.println("BRIDGE_PROBE_FAILED pong=" + pong + " start=" + (start != null)
                        + " end=" + (end != null));
                return 1;
            }
            double dx = end.x() - start.x();
            double dy = end.y() - start.y();
            double dz = end.z() - start.z();
            double horizontal = Math.sqrt(dx * dx + dz * dz);
            System.out.println(String.format(Locale.ROOT,
                    "BRIDGE_PROBE_MOVED dx=%.4f dy=%.4f dz=%.4f horizontal=%.4f", dx, dy, dz, horizontal));
            if (horizontal < 1.0) {
                System.err.println("BRIDGE_PROBE_FAILED player did not move enough");
                return 1;
            }
            System.out.println("BRIDGE_PROBE_OK");
            return 0;
        }
    }
}
