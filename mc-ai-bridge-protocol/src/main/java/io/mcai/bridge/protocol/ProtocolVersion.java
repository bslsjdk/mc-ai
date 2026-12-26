package io.mcai.bridge.protocol;

/** Version of the mc-ai control process <-> Bridge agent loopback protocol. */
public final class ProtocolVersion {
    public static final int MAJOR = 1;
    public static final int MINOR = 0;
    public static final String VERSION = MAJOR + "." + MINOR;

    private ProtocolVersion() {
    }
}
