package io.mcai.launcher;

import java.io.IOException;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.time.Duration;
import java.util.UUID;

/** Bounded-retry HTTP downloader with checksum verification and atomic replacement. */
public final class HttpDownloader {
    private final HttpClient client;
    private final int maxAttempts;

    public HttpDownloader() {
        this(3);
    }

    public HttpDownloader(int maxAttempts) {
        this.maxAttempts = Math.max(1, maxAttempts);
        this.client = HttpClient.newBuilder()
                .followRedirects(HttpClient.Redirect.NORMAL)
                .connectTimeout(Duration.ofSeconds(20))
                .build();
    }

    public String getString(String url) throws IOException {
        HttpRequest request = HttpRequest.newBuilder(URI.create(url)).timeout(Duration.ofSeconds(60)).GET().build();
        IOException last = null;
        for (int attempt = 1; attempt <= maxAttempts; attempt++) {
            try {
                HttpResponse<String> response = client.send(request, HttpResponse.BodyHandlers.ofString());
                if (response.statusCode() / 100 == 2) {
                    return response.body();
                }
                last = new IOException("HTTP " + response.statusCode() + " for " + url);
            } catch (IOException e) {
                last = e;
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                throw new IOException("interrupted while fetching " + url, e);
            }
        }
        throw last == null ? new IOException("failed to fetch " + url) : last;
    }

    /**
     * Downloads {@code url} to {@code target} unless the file already exists with the expected
     * SHA-1 (and size, when provided). The download is written to a temporary file first and
     * moved into place only after verification.
     */
    public void download(String url, Path target, String expectedSha1, long expectedSize) throws IOException {
        if (isValid(target, expectedSha1, expectedSize)) {
            return;
        }
        Files.createDirectories(target.toAbsolutePath().getParent());
        IOException last = null;
        for (int attempt = 1; attempt <= maxAttempts; attempt++) {
            Path temp = target.resolveSibling(target.getFileName() + ".part-" + UUID.randomUUID());
            try {
                HttpRequest request = HttpRequest.newBuilder(URI.create(url))
                        .timeout(Duration.ofMinutes(10)).GET().build();
                HttpResponse<Path> response = client.send(request, HttpResponse.BodyHandlers.ofFile(temp));
                if (response.statusCode() / 100 != 2) {
                    throw new IOException("HTTP " + response.statusCode() + " for " + url);
                }
                verify(temp, expectedSha1, expectedSize, url);
                moveIntoPlace(temp, target);
                return;
            } catch (IOException e) {
                last = e;
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                throw new IOException("interrupted while downloading " + url, e);
            } finally {
                Files.deleteIfExists(temp);
            }
        }
        throw last == null ? new IOException("failed to download " + url) : last;
    }

    public static boolean isValid(Path file, String expectedSha1, long expectedSize) throws IOException {
        if (!Files.isRegularFile(file)) {
            return false;
        }
        if (expectedSize >= 0 && Files.size(file) != expectedSize) {
            return false;
        }
        return expectedSha1 == null || expectedSha1.isEmpty() || expectedSha1.equalsIgnoreCase(Hash.sha1(file));
    }

    private static void verify(Path file, String expectedSha1, long expectedSize, String url) throws IOException {
        if (expectedSize >= 0 && Files.size(file) != expectedSize) {
            throw new IOException("size mismatch for " + url + ": expected " + expectedSize + ", got " + Files.size(file));
        }
        if (expectedSha1 != null && !expectedSha1.isEmpty()) {
            String actual = Hash.sha1(file);
            if (!actual.equalsIgnoreCase(expectedSha1)) {
                throw new IOException("sha1 mismatch for " + url + ": expected " + expectedSha1 + ", got " + actual);
            }
        }
    }

    private static void moveIntoPlace(Path temp, Path target) throws IOException {
        try {
            Files.move(temp, target, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
        } catch (AtomicMoveNotSupportedException e) {
            Files.move(temp, target, StandardCopyOption.REPLACE_EXISTING);
        }
    }
}
