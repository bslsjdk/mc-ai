package io.mcai.bridge.protocol;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;

/** Newline-delimited JSON framing with a hard per-frame size bound. */
public final class JsonLines {
    public static final int MAX_FRAME_BYTES = 1024 * 1024;

    private JsonLines() {
    }

    public static void write(OutputStream out, JsonObject message) throws IOException {
        byte[] bytes = (message.toString() + "\n").getBytes(StandardCharsets.UTF_8);
        if (bytes.length > MAX_FRAME_BYTES) {
            throw new IOException("frame too large: " + bytes.length);
        }
        synchronized (out) {
            out.write(bytes);
            out.flush();
        }
    }

    /** Reads one frame; returns null on EOF. Oversized frames are rejected. */
    public static JsonObject read(BufferedReader reader) throws IOException {
        String line = reader.readLine();
        if (line == null) {
            return null;
        }
        if (line.length() > MAX_FRAME_BYTES) {
            throw new IOException("frame too large: " + line.length());
        }
        return JsonParser.parseString(line).getAsJsonObject();
    }

    public static BufferedReader reader(InputStream in) {
        return new BufferedReader(new InputStreamReader(in, StandardCharsets.UTF_8), 16 * 1024);
    }
}
