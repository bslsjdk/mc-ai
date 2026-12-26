package io.mcai.launcher;

import java.nio.charset.StandardCharsets;
import java.util.UUID;

/** Credentials passed to the vanilla client. Offline accounts are for local testing only. */
public record Account(String username, String uuid, String accessToken, String userType) {
    /** Offline-mode account: token "0", legacy user type; never valid on online-mode servers. */
    public static Account offline(String username) {
        if (username == null || username.isBlank() || username.length() > 16) {
            throw new LauncherException("INVALID_ACCOUNT", "offline username must be 1..16 characters");
        }
        UUID uuid = UUID.nameUUIDFromBytes(("OfflinePlayer:" + username).getBytes(StandardCharsets.UTF_8));
        return new Account(username, uuid.toString(), "0", "legacy");
    }
}
