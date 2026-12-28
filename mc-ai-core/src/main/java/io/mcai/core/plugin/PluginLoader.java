package io.mcai.core.plugin;

import io.mcai.api.McAiPlugin;
import io.mcai.api.PluginException;

import java.io.IOException;
import java.lang.reflect.Constructor;
import java.lang.reflect.InvocationTargetException;
import java.net.URL;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

/** Instantiates a plugin entrypoint from its installed files in an isolated child-first loader. */
public final class PluginLoader {
    private PluginLoader() {
    }

    /** A loaded plugin together with the class loader that owns it; closing releases the loader. */
    public static final class LoadedPlugin implements AutoCloseable {
        private final McAiPlugin plugin;
        private final PluginClassLoader classLoader;

        LoadedPlugin(McAiPlugin plugin, PluginClassLoader classLoader) {
            this.plugin = plugin;
            this.classLoader = classLoader;
        }

        public McAiPlugin plugin() {
            return plugin;
        }

        public PluginClassLoader classLoader() {
            return classLoader;
        }

        @Override
        public void close() {
            try {
                classLoader.close();
            } catch (IOException ignored) {
                // best effort
            }
        }
    }

    public static LoadedPlugin load(Path pluginDir, PluginManifest manifest) throws IOException {
        List<URL> urls = new ArrayList<>();
        for (PluginFile file : manifest.files()) {
            Path path = pluginDir.resolve(file.path());
            if (!path.toString().endsWith(".jar")) {
                continue;
            }
            urls.add(path.toUri().toURL());
        }
        PluginClassLoader classLoader = new PluginClassLoader(urls.toArray(new URL[0]),
                PluginLoader.class.getClassLoader());
        try {
            Class<?> type = Class.forName(manifest.entrypoint(), true, classLoader);
            if (!McAiPlugin.class.isAssignableFrom(type)) {
                throw new PluginException(manifest.id(), "Entrypoint " + manifest.entrypoint()
                        + " does not implement McAiPlugin", null);
            }
            Constructor<?> constructor = type.getDeclaredConstructor();
            constructor.setAccessible(true);
            Object instance = constructor.newInstance();
            return new LoadedPlugin((McAiPlugin) instance, classLoader);
        } catch (PluginException e) {
            closeQuietly(classLoader);
            throw e;
        } catch (ReflectiveOperationException e) {
            closeQuietly(classLoader);
            Throwable cause = e instanceof InvocationTargetException ite && ite.getCause() != null
                    ? ite.getCause() : e;
            throw new PluginException(manifest.id(), "Failed to instantiate plugin "
                    + manifest.entrypoint() + ": " + cause, cause);
        }
    }

    private static void closeQuietly(PluginClassLoader classLoader) {
        try {
            classLoader.close();
        } catch (IOException ignored) {
            // ignore
        }
    }
}
