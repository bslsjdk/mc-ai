package io.mcai.core.plugin;

import java.net.URL;
import java.net.URLClassLoader;

/**
 * Child-first class loader for one plugin: classes shipped by the plugin are loaded from its own
 * JARs first (so a plugin cannot be shadowed by the host classpath), while the plugin API and the
 * JDK are always delegated to the parent. ClassLoader isolation is not a security sandbox.
 */
public final class PluginClassLoader extends URLClassLoader {
    private static final String API_PREFIX = "io.mcai.api.";

    public PluginClassLoader(URL[] urls, ClassLoader parent) {
        super(urls, parent);
    }

    @Override
    protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        synchronized (getClassLoadingLock(name)) {
            Class<?> loaded = findLoadedClass(name);
            if (loaded == null) {
                if (name.startsWith(API_PREFIX) || name.startsWith("java.") || name.startsWith("javax.")
                        || name.startsWith("jdk.") || name.startsWith("sun.")) {
                    loaded = super.loadClass(name, false);
                } else {
                    try {
                        loaded = findClass(name);
                    } catch (ClassNotFoundException notInPlugin) {
                        loaded = super.loadClass(name, false);
                    }
                }
            }
            if (resolve) {
                resolveClass(loaded);
            }
            return loaded;
        }
    }
}
