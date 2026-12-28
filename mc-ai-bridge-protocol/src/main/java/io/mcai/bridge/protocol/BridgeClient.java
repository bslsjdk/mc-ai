package io.mcai.bridge.protocol;

import com.google.gson.JsonObject;

import java.io.BufferedReader;
import java.io.Closeable;
import java.io.IOException;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.charset.StandardCharsets;

/** Control-process side of the loopback Bridge connection (auth handshake, JSON line frames). */
public final class BridgeClient implements Closeable {
    private final Socket socket;
    private final BufferedReader reader;
    private final OutputStream out;
    private final JsonObject hello;

    private BridgeClient(Socket socket, BufferedReader reader, OutputStream out, JsonObject hello) {
        this.socket = socket;
        this.reader = reader;
        this.out = out;
        this.hello = hello;
    }

    public static BridgeClient connect(BridgeEndpoint endpoint) throws IOException {
        if (!ProtocolVersion.VERSION.equals(endpoint.protocolVersion())) {
            throw new IOException("unsupported bridge protocol: " + endpoint.protocolVersion());
        }
        Socket socket = new Socket();
        socket.connect(new InetSocketAddress(InetAddress.getLoopbackAddress(), endpoint.port()), 5000);
        socket.setTcpNoDelay(true);
        socket.setSoTimeout(45000);
        try {
            BufferedReader reader = JsonLines.reader(socket.getInputStream());
            OutputStream out = socket.getOutputStream();
            JsonObject auth = new JsonObject();
            auth.addProperty("type", "auth");
            auth.addProperty("protocol", ProtocolVersion.VERSION);
            auth.addProperty("token", endpoint.token());
            JsonLines.write(out, auth);
            JsonObject reply = JsonLines.read(reader);
            if (reply == null || !"hello".equals(string(reply, "type"))) {
                throw new IOException("bridge auth rejected: " + reply);
            }
            String version = string(reply, "protocol");
            if (!ProtocolVersion.VERSION.equals(version)) {
                throw new IOException("bridge protocol mismatch: agent=" + version + " client=" + ProtocolVersion.VERSION);
            }
            return new BridgeClient(socket, reader, out, reply);
        } catch (IOException e) {
            socket.close();
            throw e;
        }
    }

    public JsonObject hello() {
        return hello;
    }

    public void send(JsonObject message) throws IOException {
        JsonLines.write(out, message);
    }

    public JsonObject read() throws IOException {
        return JsonLines.read(reader);
    }

    /** Non-blocking: returns one already-buffered line, or null when none is ready yet. */
    public JsonObject poll() throws IOException {
        return reader.ready() ? JsonLines.read(reader) : null;
    }

    public static JsonObject message(String type) {
        JsonObject object = new JsonObject();
        object.addProperty("type", type);
        return object;
    }

    public static JsonObject setInput(double forward, double sideways, boolean jump) {
        return setInput(forward, sideways, jump, false, false);
    }

    public static JsonObject setInput(double forward, double sideways, boolean jump, boolean sneak, boolean sprint) {
        JsonObject object = message("set_input");
        object.addProperty("forward", forward);
        object.addProperty("sideways", sideways);
        object.addProperty("jump", jump);
        object.addProperty("sneak", sneak);
        object.addProperty("sprint", sprint);
        return object;
    }

    public static JsonObject setLook(float yaw, float pitch) {
        JsonObject object = message("set_look");
        object.addProperty("yaw", yaw);
        object.addProperty("pitch", pitch);
        return object;
    }

    public static JsonObject releaseInput() {
        return message("release_input");
    }

    public static JsonObject ping(String id) {
        JsonObject object = message("ping");
        object.addProperty("id", id);
        return object;
    }

    private static String string(JsonObject object, String key) {
        return object.has(key) ? object.get(key).getAsString() : "";
    }

    @Override
    public void close() throws IOException {
        socket.close();
    }
}
