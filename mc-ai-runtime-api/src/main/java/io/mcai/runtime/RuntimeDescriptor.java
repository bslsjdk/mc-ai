package io.mcai.runtime;

import java.util.Set;

/** Identity and capabilities of one runtime adapter implementation. */
public record RuntimeDescriptor(
        String adapterId,
        String displayName,
        String loader,
        String loaderVersion,
        String gameVersion,
        int protocolVersion,
        Set<String> capabilities) {

    public RuntimeDescriptor {
        requireText(adapterId, "adapterId");
        requireText(displayName, "displayName");
        requireText(loader, "loader");
        requireText(loaderVersion, "loaderVersion");
        requireText(gameVersion, "gameVersion");
        if (protocolVersion <= 0) {
            throw new IllegalArgumentException("protocolVersion must be positive");
        }
        if (capabilities == null) {
            throw new IllegalArgumentException("capabilities must not be null");
        }
        for (String capability : capabilities) {
            requireText(capability, "capability");
        }
        capabilities = Set.copyOf(capabilities);
    }

    public boolean supports(String capability) {
        return capability != null && capabilities.contains(capability);
    }

    private static void requireText(String value, String field) {
        if (value == null || value.isBlank()) {
            throw new IllegalArgumentException(field + " must not be blank");
        }
    }
}
