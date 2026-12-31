package io.mcai.task;

public final class TaskException extends RuntimeException {
    private static final long serialVersionUID = 1L;
    private final TaskErrorCode code;
    private final String detail;

    public TaskException(TaskErrorCode code, String message) {
        this(code, message, "");
    }

    public TaskException(TaskErrorCode code, String message, String detail) {
        super(message);
        this.code = code;
        this.detail = detail == null ? "" : detail;
    }

    public TaskErrorCode code() {
        return code;
    }

    public String detail() {
        return detail;
    }
}
