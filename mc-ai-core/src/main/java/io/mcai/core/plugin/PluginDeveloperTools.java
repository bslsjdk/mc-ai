package io.mcai.core.plugin;

import io.mcai.api.PluginApiVersion;

import javax.tools.Diagnostic;
import javax.tools.DiagnosticCollector;
import javax.tools.JavaCompiler;
import javax.tools.JavaFileObject;
import javax.tools.StandardJavaFileManager;
import javax.tools.ToolProvider;
import java.io.IOException;
import java.io.StringWriter;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.stream.Stream;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/**
 * AI plugin scaffolding and bounded build/test/check toolchain. Code generation writes a minimal
 * mc-ai-api plugin template; build compiles with the JDK compiler under a source cap and timeout
 * and seals the jar hash into plugin.json; test runs the generated self-test in an isolated
 * class loader. No Minecraft or engine types are referenced.
 */
public final class PluginDeveloperTools {
    public static final int MAX_SOURCES = 64;
    private static final long BUILD_TIMEOUT_SECONDS = 60;

    private final PluginToolSurface surface;

    public PluginDeveloperTools(PluginToolSurface surface) {
        this.surface = surface;
    }

    /** plugin.create_project: scaffolds src/main, src/test and plugin.json for a new plugin. */
    public Map<String, Object> createProject(Path targetDir, String id, String version, String packageName,
                                             String className, List<String> permissions) throws IOException {
        if (Files.exists(targetDir) && !isEmptyDirectory(targetDir)) {
            throw new IllegalStateException("Target directory is not empty: " + targetDir);
        }
        if (packageName == null || !packageName.matches("^[a-z][a-z0-9]*(?:\\.[a-z][a-z0-9]*)*$")) {
            throw new IllegalArgumentException("Invalid Java package name: " + packageName);
        }
        if (className == null || !className.matches("^[A-Z][A-Za-z0-9]*$")) {
            throw new IllegalArgumentException("Invalid class name: " + className);
        }
        List<Object> permissionValues = new ArrayList<>();
        for (String permission : permissions == null ? List.<String>of() : permissions) {
            permissionValues.add(PluginPermission.valueOf(permission).name());
        }
        String entrypoint = packageName + "." + className;
        Map<String, Object> manifest = new LinkedHashMap<>();
        manifest.put("id", id);
        manifest.put("version", version);
        manifest.put("apiVersion", PluginApiVersion.CURRENT.toString());
        manifest.put("entrypoint", entrypoint);
        manifest.put("permissions", permissionValues);
        manifest.put("capabilities", List.of("CORE"));
        manifest.put("files", List.of(Map.of("path", "plugin.jar", "sha256", "0".repeat(64))));
        String manifestJson = Json.write(manifest);
        PluginManifestParser.parse(manifestJson);

        Path packageDir = Path.of(packageName.replace('.', '/'));
        Path mainDir = targetDir.resolve("src/main/java").resolve(packageDir);
        Path testDir = targetDir.resolve("src/test/java").resolve(packageDir);
        Files.createDirectories(mainDir);
        Files.createDirectories(testDir);
        Files.writeString(targetDir.resolve("plugin.json"), manifestJson, StandardCharsets.UTF_8);
        String source = "package " + packageName + ";\n\n"
                + "import io.mcai.api.McAiPlugin;\n"
                + "import io.mcai.api.PluginContext;\n\n"
                + "public final class " + className + " implements McAiPlugin {\n"
                + "    @Override\n"
                + "    public void onStart(PluginContext context) {\n"
                + "        // initialize plugin resources\n"
                + "    }\n\n"
                + "    @Override\n"
                + "    public void onStop(PluginContext context) {\n"
                + "        // release plugin resources\n"
                + "    }\n"
                + "}\n";
        Files.writeString(mainDir.resolve(className + ".java"), source, StandardCharsets.UTF_8);
        String test = "package " + packageName + ";\n\n"
                + "public final class " + className + "Test {\n"
                + "    private " + className + "Test() {\n"
                + "    }\n\n"
                + "    /** Self-test entry used by plugin.test; returns OK or a failure message. */\n"
                + "    public static String run() {\n"
                + "        new " + className + "();\n"
                + "        return \"OK\";\n"
                + "    }\n"
                + "}\n";
        Files.writeString(testDir.resolve(className + "Test.java"), test, StandardCharsets.UTF_8);
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("projectDir", targetDir.toAbsolutePath().toString());
        result.put("entrypoint", entrypoint);
        result.put("testClass", entrypoint + "Test");
        result.put("next", List.of("plugin.build", "plugin.test", "plugin.check"));
        return result;
    }

    /** plugin.build: compiles main sources and writes plugin.jar plus the manifest hash. */
    public Map<String, Object> build(Path projectDir) throws IOException {
        List<Path> sources = javaSources(projectDir.resolve("src/main/java"));
        if (sources.isEmpty()) {
            throw new IllegalStateException("No Java sources under " + projectDir.resolve("src/main/java"));
        }
        if (sources.size() > MAX_SOURCES) {
            throw new IllegalStateException("Too many sources in plugin project: " + sources.size());
        }
        Path classesDir = projectDir.resolve("build/classes");
        deleteRecursively(classesDir);
        Files.createDirectories(classesDir);
        CompileResult compiled = compile(sources, classesDir, apiClasspath());
        if (!compiled.ok) {
            throw new IllegalStateException("Plugin compile failed: " + compiled.output);
        }
        Path jar = projectDir.resolve("plugin.jar");
        String hash = writeJar(classesDir, jar);
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("jar", jar.toAbsolutePath().toString());
        result.put("sha256", hash);
        result.put("sources", sources.size());
        result.put("manifest", updateManifestHash(projectDir.resolve("plugin.json"), "plugin.jar", hash));
        return result;
    }

    /** plugin.test: compiles and runs the generated self-test against the built plugin jar. */
    public Map<String, Object> test(Path projectDir) throws IOException {
        Path jar = projectDir.resolve("plugin.jar");
        if (!Files.isRegularFile(jar)) {
            throw new IllegalStateException("Plugin is not built yet: " + jar);
        }
        List<Path> testSources = javaSources(projectDir.resolve("src/test/java"));
        if (testSources.isEmpty()) {
            throw new IllegalStateException("No Java test sources under " + projectDir.resolve("src/test/java"));
        }
        Path testClasses = projectDir.resolve("build/test-classes");
        deleteRecursively(testClasses);
        Files.createDirectories(testClasses);
        String classpath = apiClasspath() + java.io.File.pathSeparator + jar;
        CompileResult compiled = compile(testSources, testClasses, classpath);
        if (!compiled.ok) {
            throw new IllegalStateException("Plugin test compile failed: " + compiled.output);
        }
        PluginManifest manifest = PluginManifestParser.parse(projectDir.resolve("plugin.json"));
        String testClass = manifest.entrypoint() + "Test";
        String outcome;
        try (URLClassLoader loader = new URLClassLoader(new URL[]{
                testClasses.toUri().toURL(), jar.toUri().toURL()}, PluginDeveloperTools.class.getClassLoader())) {
            Class<?> type = Class.forName(testClass, true, loader);
            Method run = type.getDeclaredMethod("run");
            run.setAccessible(true);
            Object value = run.invoke(null);
            outcome = value == null ? "OK" : String.valueOf(value);
        } catch (ClassNotFoundException | NoSuchMethodException | IllegalAccessException failure) {
            throw new IllegalStateException("Plugin test failed: " + failure);
        } catch (InvocationTargetException failure) {
            Throwable cause = failure.getCause() == null ? failure : failure.getCause();
            throw new IllegalStateException("Plugin test threw: " + cause);
        }
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("passed", "OK".equals(outcome));
        result.put("output", outcome);
        result.put("testClass", testClass);
        return result;
    }

    /** plugin.check: manifest/API/permission/dependency checks without compiling or installing. */
    public Map<String, Object> check(Path projectDir) throws IOException {
        Map<String, Object> result = new LinkedHashMap<>();
        List<String> issues = new ArrayList<>();
        PluginManifest manifest;
        try {
            manifest = PluginManifestParser.parse(projectDir.resolve("plugin.json"));
        } catch (IOException | RuntimeException failure) {
            result.put("valid", false);
            result.put("issues", List.of(safeMessage(failure)));
            return result;
        }
        result.put("id", manifest.id());
        result.put("version", manifest.version());
        result.put("apiVersion", manifest.apiVersion());
        result.put("dangerousPermissions", manifest.permissions().stream()
                .filter(PluginPermission::dangerous).map(Enum::name).toList());
        for (PluginFile file : manifest.files()) {
            Path path = projectDir.resolve(file.path());
            if (!Files.isRegularFile(path)) {
                issues.add("missing file: " + file.path());
            } else if (!PluginStore.sha256Public(Files.readAllBytes(path)).equals(file.sha256())) {
                issues.add("hash mismatch: " + file.path());
            }
        }
        for (io.mcai.api.PluginDependency dependency : manifest.dependencies()) {
            if (surface.operations().store().find(dependency.pluginId()).isEmpty()) {
                issues.add("missing required dependency: " + dependency.pluginId());
            }
        }
        if (surface.operations().store().find(manifest.id()).isPresent()) {
            issues.add("plugin already installed: " + manifest.id());
        }
        result.put("valid", issues.isEmpty());
        result.put("issues", issues);
        return result;
    }

    private CompileResult compile(List<Path> sources, Path classesDir, String classpath) throws IOException {
        JavaCompiler compiler = ToolProvider.getSystemJavaCompiler();
        if (compiler == null) {
            throw new IllegalStateException("JDK compiler is unavailable; run build/test on a JDK");
        }
        ExecutorService executor = Executors.newSingleThreadExecutor();
        try {
            Future<CompileResult> future = executor.submit(() -> {
                DiagnosticCollector<JavaFileObject> diagnostics = new DiagnosticCollector<>();
                try (StandardJavaFileManager files = compiler.getStandardFileManager(diagnostics, null, StandardCharsets.UTF_8)) {
                    Iterable<? extends JavaFileObject> units = files.getJavaFileObjectsFromPaths(sources);
                    List<String> options = List.of("-d", classesDir.toString(), "-classpath", classpath,
                            "-Xlint:all", "-Werror");
                    StringWriter errorOut = new StringWriter();
                    JavaCompiler.CompilationTask task = compiler.getTask(errorOut, files, diagnostics, options, null, units);
                    boolean ok = Boolean.TRUE.equals(task.call());
                    StringBuilder output = new StringBuilder();
                    for (Diagnostic<? extends JavaFileObject> diagnostic : diagnostics.getDiagnostics()) {
                        if (diagnostic.getKind() == Diagnostic.Kind.ERROR) {
                            output.append(diagnostic.getMessage(null)).append('\n');
                        }
                    }
                    if (!ok && output.length() == 0) {
                        output.append(errorOut);
                    }
                    return new CompileResult(ok, output.toString().trim());
                }
            });
            return future.get(BUILD_TIMEOUT_SECONDS, TimeUnit.SECONDS);
        } catch (java.util.concurrent.TimeoutException timeout) {
            return new CompileResult(false, "compile timed out after " + BUILD_TIMEOUT_SECONDS + "s");
        } catch (InterruptedException interrupted) {
            Thread.currentThread().interrupt();
            return new CompileResult(false, "compile interrupted");
        } catch (java.util.concurrent.ExecutionException failure) {
            Throwable cause = failure.getCause() == null ? failure : failure.getCause();
            return new CompileResult(false, safeMessage(cause));
        } finally {
            executor.shutdownNow();
        }
    }

    private String apiClasspath() {
        try {
            URL location = PluginApiVersion.class.getProtectionDomain().getCodeSource().getLocation();
            if (location != null) {
                return Path.of(location.toURI()).toString();
            }
        } catch (Exception ignored) {
            // fall through
        }
        return System.getProperty("java.class.path", "");
    }

    private String updateManifestHash(Path manifestFile, String filePath, String hash) throws IOException {
        @SuppressWarnings("unchecked")
        Map<String, Object> root = (Map<String, Object>) Json.parse(Files.readString(manifestFile, StandardCharsets.UTF_8));
        List<Object> files = new ArrayList<>();
        boolean updated = false;
        if (root.get("files") instanceof List<?> list) {
            for (Object item : list) {
                if (item instanceof Map<?, ?> file && filePath.equals(String.valueOf(file.get("path")))) {
                    Map<String, Object> copy = new LinkedHashMap<>();
                    copy.put("path", filePath);
                    copy.put("sha256", hash);
                    files.add(copy);
                    updated = true;
                } else {
                    files.add(item);
                }
            }
        }
        if (!updated) {
            files.add(Map.of("path", filePath, "sha256", hash));
        }
        root.put("files", files);
        Files.writeString(manifestFile, Json.write(root), StandardCharsets.UTF_8);
        return manifestFile.toAbsolutePath().toString();
    }

    private static String writeJar(Path classesDir, Path jar) throws IOException {
        List<Path> files;
        try (Stream<Path> walk = Files.walk(classesDir)) {
            files = walk.filter(Files::isRegularFile).sorted(Comparator.naturalOrder()).toList();
        }
        try (ZipOutputStream out = new ZipOutputStream(Files.newOutputStream(jar))) {
            for (Path file : files) {
                String name = classesDir.relativize(file).toString().replace('\\', '/');
                out.putNextEntry(new ZipEntry(name));
                out.write(Files.readAllBytes(file));
                out.closeEntry();
            }
        }
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(Files.readAllBytes(jar)));
        } catch (java.security.NoSuchAlgorithmException failure) {
            throw new IllegalStateException(failure);
        }
    }

    private static List<Path> javaSources(Path root) throws IOException {
        if (!Files.isDirectory(root)) {
            return List.of();
        }
        try (Stream<Path> walk = Files.walk(root)) {
            return walk.filter(path -> path.toString().endsWith(".java"))
                    .filter(Files::isRegularFile)
                    .sorted(Comparator.naturalOrder())
                    .toList();
        }
    }

    private static boolean isEmptyDirectory(Path dir) {
        try (Stream<Path> list = Files.list(dir)) {
            return list.findAny().isEmpty();
        } catch (IOException e) {
            return false;
        }
    }

    private static void deleteRecursively(Path dir) throws IOException {
        if (!Files.exists(dir)) {
            return;
        }
        try (Stream<Path> walk = Files.walk(dir)) {
            for (Path path : walk.sorted(Comparator.reverseOrder()).toList()) {
                Files.deleteIfExists(path);
            }
        }
    }

    private static String safeMessage(Throwable failure) {
        return failure.getMessage() == null || failure.getMessage().isEmpty()
                ? failure.getClass().getSimpleName() : failure.getMessage();
    }

    private record CompileResult(boolean ok, String output) {
    }
}
