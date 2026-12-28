package io.mcai.bridge.agent;

/**
 * ASM 9.7.1 (the version cached in CI) parses class files up to major 68 (Java 24) but rejects
 * newer class-file headers such as 26.x's major 69. Minecraft class bytecode uses no new
 * constant-pool tags for this hook, so normalize only the header to 68 before ASM reads it;
 * the JVM (Java 25) accepts the re-emitted major-68 class. Older versions are untouched.
 */
final class ClassVersionCompat {
    private static final int MAX_SUPPORTED_MAJOR = 68;

    private ClassVersionCompat() {
    }

    static byte[] normalize(byte[] classfileBuffer) {
        if (classfileBuffer == null || classfileBuffer.length < 8) {
            return classfileBuffer;
        }
        int major = ((classfileBuffer[6] & 0xff) << 8) | (classfileBuffer[7] & 0xff);
        if (major <= MAX_SUPPORTED_MAJOR) {
            return classfileBuffer;
        }
        byte[] copy = classfileBuffer.clone();
        copy[6] = (byte) (MAX_SUPPORTED_MAJOR >> 8);
        copy[7] = (byte) MAX_SUPPORTED_MAJOR;
        return copy;
    }
}
