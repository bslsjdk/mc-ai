package io.mcai.launcher;

import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

/** Bounded tail reader for client/launcher logs. */
public final class LogTail {
    private static final int MAX_BYTES = 256 * 1024;

    private LogTail() {
    }

    public static List<String> tail(Path logFile, int lines) throws IOException {
        if (!Files.isRegularFile(logFile) || lines <= 0) {
            return List.of();
        }
        long length = Files.size(logFile);
        long start = Math.max(0, length - MAX_BYTES);
        byte[] buffer = new byte[(int) (length - start)];
        try (RandomAccessFile file = new RandomAccessFile(logFile.toFile(), "r")) {
            file.seek(start);
            file.readFully(buffer);
        }
        String text = new String(buffer, StandardCharsets.UTF_8);
        String[] all = text.split("\\R", -1);
        int end = all.length;
        if (end > 0 && all[end - 1].isEmpty()) {
            end--;
        }
        int from = Math.max(0, end - lines);
        List<String> result = new ArrayList<>();
        for (int i = from; i < end; i++) {
            result.add(all[i]);
        }
        return result;
    }
}
