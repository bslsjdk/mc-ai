package io.mcai.launcher;

import java.nio.file.Path;

/** A local Java runtime that can be selected to launch Minecraft. */
public record JavaInfo(Path binary, int major, String versionLine, boolean managed) {
}
