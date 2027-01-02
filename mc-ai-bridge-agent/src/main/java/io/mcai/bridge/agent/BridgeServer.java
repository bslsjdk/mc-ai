package io.mcai.bridge.agent;

import com.google.gson.JsonObject;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.JsonLines;
import io.mcai.bridge.protocol.ProtocolVersion;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.file.Path;
import java.security.SecureRandom;
import java.util.HexFormat;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Loopback IPC server inside the client JVM. One authenticated connection; bounded outbound queue
 * and command queue; all network work happens on daemon threads, the client tick only offers/polls.
 */
public final class BridgeServer {
    private static final int OUTBOUND_CAPACITY = 1024;
    private static final int COMMAND_CAPACITY = 256;

    private final ServerSocket serverSocket;
    private final String token;
    private final ArrayBlockingQueue<JsonObject> outbound = new ArrayBlockingQueue<>(OUTBOUND_CAPACITY);
    private final ConcurrentLinkedQueue<JsonObject> commands = new ConcurrentLinkedQueue<>();
    private final AtomicBoolean running = new AtomicBoolean(true);
    private final AtomicBoolean connected = new AtomicBoolean(false);
    private final AtomicLong connections = new AtomicLong();
    private volatile Socket client;
    private volatile OutputStream clientOut;
    private volatile Thread writerThread;
    private long droppedOutbound;

    private BridgeServer(ServerSocket serverSocket, String token) {
        this.serverSocket = serverSocket;
        this.token = token;
    }

    public static BridgeServer start(Path endpointFile) throws IOException {
        ServerSocket socket = new ServerSocket(0, 1, InetAddress.getLoopbackAddress());
        byte[] random = new byte[16];
        new SecureRandom().nextBytes(random);
        BridgeServer server = new BridgeServer(socket, HexFormat.of().formatHex(random));
        BridgeEndpoint.write(endpointFile, new BridgeEndpoint(socket.getLocalPort(), server.token,
                ProcessHandle.current().pid(), ProtocolVersion.VERSION));
        server.startAcceptThread();
        return server;
    }

    private void startAcceptThread() {
        Thread accept = new Thread(() -> {
            while (running.get()) {
                try {
                    Socket socket = serverSocket.accept();
                    socket.setTcpNoDelay(true);
                    handle(socket);
                } catch (IOException e) {
                    if (running.get()) {
                        System.out.println("MC_AI_AGENT_IPC_ACCEPT_ERROR " + e);
                    }
                }
            }
        }, "mcai-bridge-accept");
        accept.setDaemon(true);
        accept.start();
    }

    private void handle(Socket socket) throws IOException {
        BufferedReader reader = JsonLines.reader(socket.getInputStream());
        OutputStream out = socket.getOutputStream();
        JsonObject auth = JsonLines.read(reader);
        boolean ok = auth != null && "auth".equals(string(auth, "type"))
                && token.equals(string(auth, "token"))
                && ProtocolVersion.VERSION.equals(string(auth, "protocol"));
        if (!ok) {
            JsonObject reject = new JsonObject();
            reject.addProperty("type", "auth_rejected");
            JsonLines.write(out, reject);
            socket.close();
            return;
        }
        if (!connected.compareAndSet(false, true)) {
            socket.close();
            return;
        }
        this.client = socket;
        this.clientOut = out;
        connections.incrementAndGet();
        JsonObject hello = new JsonObject();
        hello.addProperty("type", "hello");
        hello.addProperty("protocol", ProtocolVersion.VERSION);
        hello.addProperty("agent", "mc-ai-bridge-agent");
        hello.addProperty("gameVersion", System.getProperty("mcai.agent.gameVersion", ""));
        JsonLines.write(out, hello);
        System.out.println("MC_AI_AGENT_IPC_CONNECTED");
        System.out.flush();
        Thread writer = new Thread(() -> {
            try {
                while (connected.get() && running.get() && this.client == socket) {
                    JsonObject message = outbound.take();
                    if (this.client != socket) {
                        break;
                    }
                    JsonLines.write(out, message);
                }
            } catch (IOException | InterruptedException e) {
                // connection closed or interrupted
            } finally {
                closeClient(socket);
            }
        }, "mcai-bridge-writer");
        writer.setDaemon(true);
        writerThread = writer;
        writer.start();
        try {
            JsonObject message;
            while ((message = JsonLines.read(reader)) != null) {
                if (commands.size() >= COMMAND_CAPACITY) {
                    continue;
                }
                commands.offer(message);
            }
        } catch (IOException e) {
            // connection closed
        } finally {
            closeClient(socket);
        }
    }

    private void closeClient(Socket socket) {
        if (this.client != socket) {
            return;
        }
        connected.set(false);
        client = null;
        clientOut = null;
        Thread writer = writerThread;
        writerThread = null;
        if (writer != null) {
            writer.interrupt();
        }
        try {
            socket.close();
        } catch (IOException ignored) {
            // ignore
        }
        outbound.clear();
        commands.clear();
    }

    /** Offers a message to the bounded outbound queue; drops it when the control side is too slow. */
    public void send(JsonObject message) {
        if (!connected.get()) {
            return;
        }
        if (!outbound.offer(message)) {
            droppedOutbound++;
            if (droppedOutbound == 1 || droppedOutbound % 100 == 0) {
                System.out.println("MC_AI_AGENT_OUTBOUND_DROP droppedOutbound=" + droppedOutbound
                        + " capacity=" + OUTBOUND_CAPACITY + " type="
                        + (message != null && message.has("type") ? message.get("type").getAsString() : "?"));
            }
        }
    }

    public JsonObject pollCommand() {
        return commands.poll();
    }

    public boolean isConnected() {
        return connected.get();
    }

    /** Monotonic counter of accepted control connections (used to resend world_state on reconnect). */
    public long connections() {
        return connections.get();
    }

    public int port() {
        return serverSocket.getLocalPort();
    }

    public long droppedOutbound() {
        return droppedOutbound;
    }

    private static String string(JsonObject object, String key) {
        return object.has(key) ? object.get(key).getAsString() : "";
    }
}
