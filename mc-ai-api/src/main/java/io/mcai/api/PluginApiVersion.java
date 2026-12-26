package io.mcai.api;

import java.util.Objects;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Version of the public plugin API. Compatibility is same-major and plugin-minor <= current-minor. */
public final class PluginApiVersion {
    private static final Pattern FORMAT = Pattern.compile("^(0|[1-9]\\d*)\\.(0|[1-9]\\d*)$");

    /** Current plugin API version provided by this mc-ai line. */
    public static final PluginApiVersion CURRENT = new PluginApiVersion(1, 0);

    private final int major;
    private final int minor;

    public PluginApiVersion(int major, int minor) {
        if (major < 0 || minor < 0) {
            throw new IllegalArgumentException("API version components must be non-negative");
        }
        this.major = major;
        this.minor = minor;
    }

    public static PluginApiVersion of(int major, int minor) {
        return new PluginApiVersion(major, minor);
    }

    public static PluginApiVersion parse(String text) {
        if (text == null) {
            throw new IllegalArgumentException("API version text must not be null");
        }
        Matcher matcher = FORMAT.matcher(text);
        if (!matcher.matches()) {
            throw new IllegalArgumentException("Invalid API version '" + text + "', expected MAJOR.MINOR");
        }
        return new PluginApiVersion(Integer.parseInt(matcher.group(1)), Integer.parseInt(matcher.group(2)));
    }

    public int major() {
        return major;
    }

    public int minor() {
        return minor;
    }

    /**
     * Returns true when a plugin requiring {@code required} can run on this API version.
     * Different major versions are always incompatible; a plugin may require an older minor
     * version of the same major, but never a newer minor version.
     */
    public boolean isCompatibleWith(PluginApiVersion required) {
        Objects.requireNonNull(required, "required");
        return required.major == this.major && required.minor <= this.minor;
    }

    @Override
    public boolean equals(Object other) {
        if (this == other) {
            return true;
        }
        if (!(other instanceof PluginApiVersion that)) {
            return false;
        }
        return major == that.major && minor == that.minor;
    }

    @Override
    public int hashCode() {
        return Objects.hash(major, minor);
    }

    @Override
    public String toString() {
        return major + "." + minor;
    }
}
