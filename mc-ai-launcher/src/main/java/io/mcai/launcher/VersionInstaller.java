package io.mcai.launcher;

import com.google.gson.JsonObject;
import io.mcai.version.SupportLevel;
import io.mcai.version.VersionDescriptor;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.Consumer;

/** Installs an official Minecraft client version (jar, libraries, assets, log config) into a root directory. */
public final class VersionInstaller {
    public static final String MANIFEST_URL = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
    public static final String ASSET_BASE = "https://resources.download.minecraft.net/";

    public record InstalledVersion(String id, Path versionDir, Path clientJar, String assetIndexId,
                                   Path logConfig, Path serverJar) {
    }

    /** Asset selection/byte accounting for one install (resource minimization v1). */
    public record AssetStats(AssetPolicy policy, int totalObjects, int keptObjects, int skippedObjects,
                             long totalBytes, long keptBytes, long skippedBytes) {
        public String summary() {
            return "assets policy=" + policy.name().toLowerCase(java.util.Locale.ROOT)
                    + " totalObjects=" + totalObjects + " keptObjects=" + keptObjects
                    + " skippedObjects=" + skippedObjects + " totalBytes=" + totalBytes
                    + " keptBytes=" + keptBytes + " skippedBytes=" + skippedBytes;
        }
    }

    public record InstallReport(InstalledVersion version, AssetPolicy assetPolicy, AssetStats assets,
                                VersionDescriptor descriptor, long installMillis) {
    }

    private final Path root;
    private final HttpDownloader http;
    private final Platform platform;
    private final Consumer<String> log;

    public VersionInstaller(Path root, Platform platform, HttpDownloader http, Consumer<String> log) {
        this.root = root.toAbsolutePath().normalize();
        this.platform = platform;
        this.http = http;
        this.log = log == null ? ignored -> { } : log;
    }

    public VersionManifest fetchManifest() throws IOException {
        return VersionManifest.parse(http.getString(MANIFEST_URL));
    }

    public VersionJson loadInstalledVersion(String versionId) throws IOException {
        Path json = versionDir(versionId).resolve(versionId + ".json");
        if (!Files.isRegularFile(json)) {
            throw new LauncherException("VERSION_NOT_INSTALLED", "version json missing: " + json);
        }
        return VersionJson.parse(Files.readString(json, StandardCharsets.UTF_8));
    }

    public InstalledVersion install(String versionId, boolean withServer) throws IOException {
        return install(versionId, withServer, AssetPolicy.MINIMAL, false);
    }

    public InstalledVersion install(String versionId, boolean withServer, AssetPolicy assetPolicy)
            throws IOException {
        return install(versionId, withServer, assetPolicy, false);
    }

    public InstalledVersion install(String versionId, boolean withServer, AssetPolicy assetPolicy,
                                    boolean allowUnverified) throws IOException {
        return installWithReport(versionId, withServer, assetPolicy, allowUnverified).version();
    }

    public InstallReport installWithReport(String versionId, boolean withServer, AssetPolicy assetPolicy,
                                           boolean allowUnverified) throws IOException {
        long started = System.nanoTime();
        AssetPolicy policy = assetPolicy == null ? AssetPolicy.MINIMAL : assetPolicy;
        LauncherVersionCatalog catalog = new LauncherVersionCatalog();
        for (String warning : catalog.warnings()) log.accept(warning);
        VersionDescriptor descriptor = catalog.descriptor(versionId).orElse(null);
        if (descriptor == null) {
            if (!allowUnverified) {
                throw new LauncherException("VERSION_UNSUPPORTED",
                        "version " + versionId + " is not in the support matrix; pass --allow-unverified-version to try it");
            }
            log.accept("SUPPORT_WARNING unregistered version " + versionId + " treated as UNVERIFIED");
        } else if (descriptor.supportLevel() == SupportLevel.UNSUPPORTED && !allowUnverified) {
            throw new LauncherException("VERSION_UNSUPPORTED", "version " + versionId + " is UNSUPPORTED: "
                    + descriptor.unsupportedReason());
        } else if (!descriptor.supported()) {
            log.accept("SUPPORT_WARNING " + versionId + " is " + descriptor.supportLevel()
                    + "; not claiming supported until real-client evidence exists");
        } else {
            log.accept("support " + versionId + " " + descriptor.role() + " " + descriptor.supportLevel()
                    + " adapter=" + descriptor.adapterId());
        }

        log.accept("fetching version manifest");
        VersionManifest manifest = fetchManifest();
        VersionManifest.Entry entry = manifest.find(versionId);
        if (entry == null) {
            throw new LauncherException("VERSION_NOT_FOUND", "version not in manifest: " + versionId);
        }
        Path versionDir = versionDir(versionId);
        Files.createDirectories(versionDir);
        Path versionJsonPath = versionDir.resolve(versionId + ".json");
        http.download(entry.url(), versionJsonPath, entry.sha1(), -1);
        VersionJson version = VersionJson.parse(Files.readString(versionJsonPath, StandardCharsets.UTF_8));
        log.accept("version " + version.id() + " (" + version.type() + "), java " + version.javaMajor());

        VersionJson.Download client = version.downloads().get("client");
        if (client == null) {
            throw new LauncherException("INVALID_VERSION", "version json has no client download");
        }
        Path clientJar = versionDir.resolve(versionId + ".jar");
        http.download(client.url(), clientJar, client.sha1(), client.size());

        int libraries = 0;
        for (VersionJson.Library library : version.libraries()) {
            if (!Rules.allowed(library.rules(), platform, Map.of())) {
                continue;
            }
            VersionJson.Download artifact = library.artifact();
            if (artifact == null || artifact.path() == null) {
                continue;
            }
            Path target = root.resolve("libraries").resolve(artifact.path()).normalize();
            if (!target.startsWith(root.resolve("libraries"))) {
                throw new LauncherException("INVALID_LIBRARY", "library path escapes root: " + artifact.path());
            }
            http.download(artifact.url(), target, artifact.sha1(), artifact.size());
            libraries++;
        }
        log.accept("libraries ready: " + libraries);

        VersionJson.Download assetIndexDownload = version.assetIndex();
        Path assetIndexPath = root.resolve("assets").resolve("indexes").resolve(version.assets() + ".json");
        http.download(assetIndexDownload.url(), assetIndexPath, assetIndexDownload.sha1(), assetIndexDownload.size());
        AssetIndex assetIndex = AssetIndex.parse(Files.readString(assetIndexPath, StandardCharsets.UTF_8));
        AssetStats assetStats = applyAssetPolicy(assetIndex, assetIndexPath, policy);
        log.accept(assetStats.summary());
        downloadAssets(assetIndex, policy);

        Path logConfig = null;
        VersionJson.LogConfig logging = version.logging();
        if (logging != null && logging.file() != null) {
            logConfig = root.resolve("assets").resolve("log_configs").resolve(logging.id());
            http.download(logging.file().url(), logConfig, logging.file().sha1(), logging.file().size());
        }

        Path serverJar = null;
        if (withServer) {
            VersionJson.Download server = version.downloads().get("server");
            if (server == null) {
                throw new LauncherException("INVALID_VERSION", "version json has no server download");
            }
            serverJar = versionDir.resolve("server.jar");
            http.download(server.url(), serverJar, server.sha1(), server.size());
            log.accept("server jar ready: " + serverJar);
        }

        JsonObject marker = new JsonObject();
        marker.addProperty("id", versionId);
        marker.addProperty("clientSha1", client.sha1());
        marker.addProperty("assetIndexId", version.assets());
        marker.addProperty("assetPolicy", policy.name().toLowerCase(java.util.Locale.ROOT));
        marker.addProperty("assetsTotalObjects", assetStats.totalObjects());
        marker.addProperty("assetsKeptObjects", assetStats.keptObjects());
        marker.addProperty("assetsSkippedObjects", assetStats.skippedObjects());
        marker.addProperty("assetsTotalBytes", assetStats.totalBytes());
        marker.addProperty("assetsKeptBytes", assetStats.keptBytes());
        marker.addProperty("assetsSkippedBytes", assetStats.skippedBytes());
        if (descriptor != null) {
            marker.addProperty("supportLevel", descriptor.supportLevel().name());
            marker.addProperty("versionRole", descriptor.role().name());
            marker.addProperty("adapterId", descriptor.adapterId());
            marker.addProperty("family", descriptor.family());
            marker.addProperty("javaMajor", descriptor.javaMajor());
        } else {
            marker.addProperty("supportLevel", "UNVERIFIED");
        }
        marker.addProperty("installedAt", java.time.Instant.now().toString());
        Files.writeString(versionDir.resolve("mcai-install.json"), Json.pretty(marker), StandardCharsets.UTF_8);
        log.accept("installed version " + versionId);
        long installMillis = (System.nanoTime() - started) / 1_000_000L;
        return new InstallReport(new InstalledVersion(versionId, versionDir, clientJar, version.assets(),
                logConfig, serverJar), policy, assetStats, descriptor, installMillis);
    }

    public InstalledVersion installed(String versionId) throws IOException {
        Path versionDir = versionDir(versionId);
        Path clientJar = versionDir.resolve(versionId + ".jar");
        if (!Files.isRegularFile(clientJar) || !Files.isRegularFile(versionDir.resolve(versionId + ".json"))) {
            throw new LauncherException("VERSION_NOT_INSTALLED", "version is not installed: " + versionId);
        }
        VersionJson version = loadInstalledVersion(versionId);
        Path logConfig = null;
        if (version.logging() != null) {
            Path candidate = root.resolve("assets").resolve("log_configs").resolve(version.logging().id());
            if (Files.isRegularFile(candidate)) {
                logConfig = candidate;
            }
        }
        Path serverJar = versionDir.resolve("server.jar");
        return new InstalledVersion(versionId, versionDir, clientJar, version.assets(), logConfig,
                Files.isRegularFile(serverJar) ? serverJar : null);
    }

    public List<String> listInstalled() throws IOException {
        Path versions = root.resolve("versions");
        if (!Files.isDirectory(versions)) {
            return List.of();
        }
        List<String> ids = new ArrayList<>();
        try (var stream = Files.list(versions)) {
            stream.filter(Files::isDirectory)
                    .filter(dir -> Files.isRegularFile(dir.resolve(dir.getFileName() + ".json")))
                    .forEach(dir -> ids.add(dir.getFileName().toString()));
        }
        ids.sort(String::compareTo);
        return ids;
    }

    public Path root() {
        return root;
    }

    private Path versionDir(String versionId) {
        if (versionId == null || !versionId.matches("[A-Za-z0-9._-]+")) {
            throw new LauncherException("INVALID_VERSION", "invalid version id: " + versionId);
        }
        return root.resolve("versions").resolve(versionId);
    }

    static AssetStats applyAssetPolicy(AssetIndex index, Path indexPath, AssetPolicy policy) throws IOException {
        int total = 0, kept = 0, skipped = 0;
        long totalBytes = 0, keptBytes = 0, skippedBytes = 0;
        JsonObject root = Json.parseObject(Files.readString(indexPath, StandardCharsets.UTF_8));
        JsonObject filtered = new JsonObject();
        JsonObject originalObjects = root.getAsJsonObject("objects");
        for (String key : originalObjects.keySet()) {
            total++;
            long size = index.objects().containsKey(key) ? index.objects().get(key).size() : -1;
            if (size > 0) totalBytes += size;
            if (policy.keep(key)) {
                kept++;
                if (size > 0) keptBytes += size;
                filtered.add(key, originalObjects.get(key));
            } else {
                skipped++;
                if (size > 0) skippedBytes += size;
            }
        }
        if (policy != AssetPolicy.FULL) {
            root.add("objects", filtered);
            Files.writeString(indexPath, Json.compact(root), StandardCharsets.UTF_8);
        }
        return new AssetStats(policy, total, kept, skipped, totalBytes, keptBytes, skippedBytes);
    }

    private void downloadAssets(AssetIndex index, AssetPolicy policy) throws IOException {
        Path objects = root.resolve("assets").resolve("objects");
        List<Map.Entry<String, AssetIndex.AssetObject>> entries = new ArrayList<>();
        for (Map.Entry<String, AssetIndex.AssetObject> entry : index.objects().entrySet()) {
            if (policy.keep(entry.getKey())) entries.add(entry);
        }
        log.accept("assets to check: " + entries.size());
        ExecutorService pool = Executors.newFixedThreadPool(8, runnable -> {
            Thread thread = new Thread(runnable, "mcai-asset-downloader");
            thread.setDaemon(true);
            return thread;
        });
        AtomicInteger done = new AtomicInteger();
        try {
            List<Future<?>> futures = new ArrayList<>(entries.size());
            for (Map.Entry<String, AssetIndex.AssetObject> entry : entries) {
                AssetIndex.AssetObject object = entry.getValue();
                String hash = object.hash();
                if (hash == null || !hash.matches("[0-9a-f]{40}")) {
                    throw new LauncherException("INVALID_ASSET", "bad asset hash for " + entry.getKey());
                }
                Path target = objects.resolve(hash.substring(0, 2)).resolve(hash);
                futures.add(pool.submit(() -> {
                    try {
                        http.download(ASSET_BASE + hash.substring(0, 2) + "/" + hash, target, hash, object.size());
                        int count = done.incrementAndGet();
                        if (count % 1000 == 0) {
                            log.accept("assets downloaded: " + count + "/" + entries.size());
                        }
                    } catch (IOException e) {
                        throw new LauncherException("ASSET_DOWNLOAD_FAILED", "asset " + entry.getKey() + ": " + e.getMessage(), e);
                    }
                    return null;
                }));
            }
            for (Future<?> future : futures) {
                try {
                    future.get();
                } catch (ExecutionException e) {
                    if (e.getCause() instanceof LauncherException launcherException) {
                        throw launcherException;
                    }
                    throw new IOException("asset download failed", e.getCause());
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    throw new IOException("interrupted while downloading assets", e);
                }
            }
        } finally {
            pool.shutdownNow();
        }
    }
}
