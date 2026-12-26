package io.mcai.launcher;

/** Unchecked failure of a launcher operation, with a stable machine-readable code. */
public final class LauncherException extends RuntimeException {
    private static final long serialVersionUID = 1L;
    private final String code;

    public LauncherException(String code, String message) {
        super(message);
        this.code = code;
    }

    public LauncherException(String code, String message, Throwable cause) {
        super(message, cause);
        this.code = code;
    }

    public String code() {
        return code;
    }
}
