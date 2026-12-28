package io.mcai.core.plugin;

import io.mcai.api.PluginDependency;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.time.Instant;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HexFormat;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Optional;
import java.util.Set;
import java.util.stream.Stream;

/**
 * Managed plugin directory: {@code <root>/<id>/<version>/plugin.json + files}, with
 * {@code <root>/.state/} holding the enabled list, permission grants and the install
 * transaction log. Installs are staged in a temporary directory and moved into place atomically;
 * a failed verification never leaves a half-installed plugin behind.
 */
public final class PluginStore {
    private final Path root;
    private final Path stateDir;
    private final PluginGrants grants;

    public record InstalledPlugin(PluginManifest manifest, Path dir, String contentHash) {
        public String id() { return manifest.id(); }

        public String version() { return manifest.version(); }
    }

    public PluginStore(Path root) {
        this.root = root;
        this.stateDir = root.resolve(".state");
        this.grants = new PluginGrants(stateDir.resolve("grants.json"));
    }

    public PluginGrants grants() {
        return grants;
    }

    /** Installs a new plugin from a source directory containing plugin.json and its files. */
    public InstalledPlugin install(Path sourceDir) throws IOException {
        PluginManifest manifest = PluginManifestParser.parse(sourceDir.resolve("plugin.json"));
        verifySource(sourceDir, manifest);
        if (find(manifest.id()).isPresent()) {
            throw new IllegalStateException("Plugin '" + manifest.id() + "' is already installed");
        }
        checkDependencies(manifest);
        Path target = root.resolve(manifest.id()).resolve(manifest.version());
        if (Files.exists(target)) {
            throw new IllegalStateException("Plugin '" + manifest.id() + "' version " + manifest.version()
                    + " is already present");
        }
        copyAtomically(sourceDir, manifest, target);
        record("install", manifest);
        return new InstalledPlugin(manifest, target, contentHash(manifest));
    }

    /** Updates an installed plugin to a newer version; the old version is removed only after success. */
    public InstalledPlugin update(Path sourceDir) throws IOException {
        PluginManifest manifest = PluginManifestParser.parse(sourceDir.resolve("plugin.json"));
        verifySource(sourceDir, manifest);
        InstalledPlugin existing = find(manifest.id())
                .orElseThrow(() -> new IllegalStateException("Plugin '" + manifest.id() + "' is not installed"));
        if (compareVersions(manifest.version(), existing.version()) <= 0) {
            throw new IllegalStateException("Update version " + manifest.version()
                    + " must be greater than installed " + existing.version());
        }
        checkDependencies(manifest);
        Path target = root.resolve(manifest.id()).resolve(manifest.version());
        copyAtomically(sourceDir, manifest, target);
        deleteRecursively(existing.dir());
        record("update", manifest);
        return new InstalledPlugin(manifest, target, contentHash(manifest));
    }

    /** Removes an installed plugin; refused when another installed plugin depends on it. */
    public void uninstall(String id) throws IOException {
        InstalledPlugin existing = find(id)
                .orElseThrow(() -> new IllegalStateException("Plugin '" + id + "' is not installed"));
        for (InstalledPlugin other : installed()) {
            if (other.id().equals(id)) continue;
            for (PluginDependency dependency : other.manifest().dependencies()) {
                if (dependency.pluginId().equals(id)) {
                    throw new IllegalStateException("Plugin '" + other.id() + "' depends on '" + id + "'");
                }
            }
        }
        deleteRecursively(root.resolve(id));
        Set<String> enabled = new LinkedHashSet<>(enabled());
        if (enabled.remove(id)) {
            saveEnabled(enabled);
        }
        grants.revoke(id);
        record("uninstall", existing.manifest());
    }

    public List<InstalledPlugin> installed() {
        List<InstalledPlugin> result = new ArrayList<>();
        if (!Files.isDirectory(root)) {
            return result;
        }
        try (Stream<Path> ids = Files.list(root)) {
            for (Path idDir : ids.sorted().toList()) {
                if (!Files.isDirectory(idDir) || idDir.getFileName().toString().startsWith(".")) continue;
                try (Stream<Path> versions = Files.list(idDir)) {
                    for (Path versionDir : versions.sorted().toList()) {
                        Path manifestFile = versionDir.resolve("plugin.json");
                        if (!Files.isRegularFile(manifestFile)) continue;
                        try {
                            PluginManifest manifest = PluginManifestParser.parse(manifestFile);
                            result.add(new InstalledPlugin(manifest, versionDir, contentHash(manifest)));
                        } catch (RuntimeException ignored) {
                            // invalid manifest on disk is skipped during discovery
                        }
                    }
                }
            }
        } catch (IOException e) {
            throw new IllegalStateException("Failed to scan plugin directory: " + e.getMessage(), e);
        }
        return result;
    }

    public Optional<InstalledPlugin> find(String id) {
        if (id == null) return Optional.empty();
        for (InstalledPlugin plugin : installed()) {
            if (plugin.id().equals(id)) return Optional.of(plugin);
        }
        return Optional.empty();
    }

    public void enable(String id) throws IOException {
        if (find(id).isEmpty()) {
            throw new IllegalStateException("Plugin '" + id + "' is not installed");
        }
        Set<String> enabled = new LinkedHashSet<>(enabled());
        if (enabled.add(id)) saveEnabled(enabled);
    }

    public void disable(String id) throws IOException {
        Set<String> enabled = new LinkedHashSet<>(enabled());
        if (enabled.remove(id)) saveEnabled(enabled);
    }

    public Set<String> enabled() {
        Path file = stateDir.resolve("enabled.json");
        if (!Files.isRegularFile(file)) return Set.of();
        try {
            Object root = Json.parse(Files.readString(file, StandardCharsets.UTF_8));
            Set<String> ids = new LinkedHashSet<>();
            if (root instanceof java.util.List<?> list) {
                for (Object element : list) ids.add(String.valueOf(element));
            }
            return ids;
        } catch (IOException | RuntimeException e) {
            return Set.of();
        }
    }

    public boolean isEnabled(String id) {
        return enabled().contains(id);
    }

    private void saveEnabled(Set<String> ids) throws IOException {
        Files.createDirectories(stateDir);
        java.util.List<Object> array = new ArrayList<>(ids);
        Files.writeString(stateDir.resolve("enabled.json"), Json.write(array), StandardCharsets.UTF_8);
    }

    /** Stable content hash over the manifest identity and the declared file digests. */
    public static String contentHash(PluginManifest manifest) {
        StringBuilder sb = new StringBuilder();
        sb.append(manifest.id()).append('\n').append(manifest.version()).append('\n')
                .append(manifest.entrypoint()).append('\n');
        List<PluginFile> files = new ArrayList<>(manifest.files());
        files.sort(Comparator.comparing(PluginFile::path));
        for (PluginFile file : files) {
            sb.append(file.path()).append(':').append(file.sha256()).append('\n');
        }
        return sha256(sb.toString().getBytes(StandardCharsets.UTF_8));
    }

    private static void verifySource(Path sourceDir, PluginManifest manifest) throws IOException {
        for (PluginFile file : manifest.files()) {
            Path path = sourceDir.resolve(file.path());
            if (!Files.isRegularFile(path)) {
                throw new IllegalStateException("Plugin file missing: " + file.path());
            }
            String actual = sha256(Files.readAllBytes(path));
            if (!actual.equals(file.sha256())) {
                throw new IllegalStateException("Plugin file hash mismatch for " + file.path()
                        + ": expected " + file.sha256() + " got " + actual);
            }
        }
    }

    private void checkDependencies(PluginManifest manifest) {
        for (PluginDependency dependency : manifest.dependencies()) {
            if (find(dependency.pluginId()).isEmpty()) {
                throw new IllegalStateException("Plugin '" + manifest.id() + "' is missing required dependency '"
                        + dependency.pluginId() + "'");
            }
        }
    }

    private void copyAtomically(Path sourceDir, PluginManifest manifest, Path target) throws IOException {
        Path parent = target.getParent();
        Files.createDirectories(parent);
        Path staging = parent.resolve(".staging-" + System.nanoTime());
        try {
            Files.createDirectories(staging);
            Files.copy(sourceDir.resolve("plugin.json"), staging.resolve("plugin.json"));
            for (PluginFile file : manifest.files()) {
                Path dest = staging.resolve(file.path());
                Files.createDirectories(dest.getParent());
                Files.copy(sourceDir.resolve(file.path()), dest);
            }
            try {
                Files.move(staging, target, StandardCopyOption.ATOMIC_MOVE);
            } catch (IOException atomicFailed) {
                Files.move(staging, target);
            }
        } finally {
            if (Files.exists(staging)) {
                deleteRecursively(staging);
            }
        }
    }

    private void record(String action, PluginManifest manifest) {
        try {
            Files.createDirectories(stateDir);
            String line = Instant.now() + " " + action + " " + manifest.id() + "@" + manifest.version()
                    + " " + contentHash(manifest) + "\n";
            Files.writeString(stateDir.resolve("transactions.log"), line, StandardCharsets.UTF_8,
                    java.nio.file.StandardOpenOption.CREATE, java.nio.file.StandardOpenOption.APPEND);
        } catch (IOException ignored) {
            // transaction log is best effort
        }
    }

    private static void deleteRecursively(Path dir) throws IOException {
        if (!Files.exists(dir)) return;
        try (Stream<Path> walk = Files.walk(dir)) {
            for (Path path : walk.sorted(Comparator.reverseOrder()).toList()) {
                Files.deleteIfExists(path);
            }
        }
    }

    /** Compares MAJOR.MINOR.PATCH (pre-release/build suffixes are ignored). */
    public static int compareVersions(String left, String right) {
        int[] a = numericParts(left);
        int[] b = numericParts(right);
        for (int i = 0; i < 3; i++) {
            int cmp = Integer.compare(a[i], b[i]);
            if (cmp != 0) return cmp;
        }
        return 0;
    }

    private static int[] numericParts(String version) {
        String core = version;
        int cut = core.indexOf('-');
        if (cut < 0) cut = core.indexOf('+');
        if (cut >= 0) core = core.substring(0, cut);
        String[] parts = core.split("\\.");
        return new int[]{Integer.parseInt(parts[0]), Integer.parseInt(parts[1]), Integer.parseInt(parts[2])};
    }

    /** Hex SHA-256 helper for manifest verification by callers outside the store package. */
    public static String sha256Public(byte[] data) {
        return sha256(data);
    }

    private static String sha256(byte[] data) {
        try {
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            return HexFormat.of().formatHex(digest.digest(data));
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }
}
