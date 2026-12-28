package io.mcai.launcher;

import java.nio.file.Path;
import java.util.List;

/** Everything needed to start one vanilla client process. */
public record LaunchOptions(Path root, String versionId, Path gameDir, Account account, Path javaPath,
                            int memoryMb, List<String> jvmArgs, List<String> gameArgs, Path logFile,
                            Path sessionFile, boolean headless) {
}
