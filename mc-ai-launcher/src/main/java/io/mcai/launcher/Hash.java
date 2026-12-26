package io.mcai.launcher;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HexFormat;

/** SHA-1/SHA-256 helpers used for download and file integrity checks. */
public final class Hash {
    private Hash() {
    }

    public static String sha1(Path file) throws IOException {
        return digest("SHA-1", file);
    }

    public static String sha256(Path file) throws IOException {
        return digest("SHA-256", file);
    }

    public static String sha1(byte[] data) {
        return HexFormat.of().formatHex(digest("SHA-1", data));
    }

    private static String digest(String algorithm, Path file) throws IOException {
        MessageDigest md = newDigest(algorithm);
        try (InputStream in = Files.newInputStream(file)) {
            byte[] buffer = new byte[64 * 1024];
            int read;
            while ((read = in.read(buffer)) != -1) {
                md.update(buffer, 0, read);
            }
        }
        return HexFormat.of().formatHex(md.digest());
    }

    private static byte[] digest(String algorithm, byte[] data) {
        return newDigest(algorithm).digest(data);
    }

    private static MessageDigest newDigest(String algorithm) {
        try {
            return MessageDigest.getInstance(algorithm);
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException("JVM lacks " + algorithm, e);
        }
    }
}
