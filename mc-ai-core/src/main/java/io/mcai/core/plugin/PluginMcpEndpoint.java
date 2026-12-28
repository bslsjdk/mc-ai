package io.mcai.core.plugin;

import com.sun.net.httpserver.HttpExchange;
import com.sun.net.httpserver.HttpServer;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Loopback MCP/HTTP transport exposing {@link PluginToolSurface} as JSON-RPC tools and resources.
 * Every request requires a per-process bearer token; body size is bounded and no credentials are
 * logged or echoed. The transport is dependency-free (JDK HttpServer + core's minimal Json).
 */
public final class PluginMcpEndpoint implements AutoCloseable {
    private static final int MAX_BODY = 256 * 1024;
    private static final String PROTOCOL_VERSION = "2025-03-26";

    private final HttpServer server;
    private final String token;
    private final PluginToolSurface surface;

    private PluginMcpEndpoint(HttpServer server, String token, PluginToolSurface surface) {
        this.server = server;
        this.token = token;
        this.surface = surface;
    }

    /** Starts a loopback-only endpoint on an ephemeral port and writes url/token to endpointFile. */
    public static PluginMcpEndpoint start(PluginToolSurface surface, Path endpointFile) throws IOException {
        byte[] random = new byte[24];
        new SecureRandom().nextBytes(random);
        String token = HexFormat.of().formatHex(random);
        HttpServer server = HttpServer.create(new InetSocketAddress(InetAddress.getLoopbackAddress(), 0), 0);
        PluginMcpEndpoint endpoint = new PluginMcpEndpoint(server, token, surface);
        server.createContext("/mcp", endpoint::handle);
        server.setExecutor(null);
        server.start();
        if (endpointFile != null) {
            if (endpointFile.toAbsolutePath().getParent() != null) {
                Files.createDirectories(endpointFile.toAbsolutePath().getParent());
            }
            Map<String, Object> config = new LinkedHashMap<>();
            config.put("url", endpoint.url());
            config.put("token", token);
            Files.writeString(endpointFile, Json.write(config), StandardCharsets.UTF_8);
        }
        return endpoint;
    }

    public String url() {
        return "http://127.0.0.1:" + server.getAddress().getPort() + "/mcp";
    }

    public String token() {
        return token;
    }

    private void handle(HttpExchange exchange) throws IOException {
        try {
            if (!"POST".equals(exchange.getRequestMethod())) {
                send(exchange, 405, "{\"error\":\"method not allowed\"}");
                return;
            }
            String auth = exchange.getRequestHeaders().getFirst("Authorization");
            if (!("Bearer " + token).equals(auth)) {
                send(exchange, 401, "{\"error\":\"unauthorized\"}");
                return;
            }
            byte[] body = readBounded(exchange.getRequestBody(), MAX_BODY);
            if (body == null) {
                send(exchange, 413, "{\"error\":\"body too large\"}");
                return;
            }
            Object parsed;
            try {
                parsed = Json.parse(new String(body, StandardCharsets.UTF_8));
            } catch (IllegalArgumentException badJson) {
                sendJson(exchange, reply(null, error(-32700, "Parse error")));
                return;
            }
            if (!(parsed instanceof Map<?, ?> request)) {
                sendJson(exchange, reply(null, error(-32600, "Invalid Request")));
                return;
            }
            Object id = request.get("id");
            String method = string(request.get("method"));
            if (method.isEmpty()) {
                sendJson(exchange, reply(id, error(-32600, "Invalid Request")));
                return;
            }
            if (method.startsWith("notifications/")) {
                send(exchange, 202, "");
                return;
            }
            Object result = dispatch(method, asMap(request.get("params")));
            if (result instanceof Map<?, ?> map && map.containsKey("__mcpError")) {
                @SuppressWarnings("unchecked")
                Map<String, Object> err = (Map<String, Object>) map.get("__mcpError");
                sendJson(exchange, reply(id, err));
            } else {
                sendJson(exchange, reply(id, result));
            }
        } catch (RuntimeException failure) {
            sendJson(exchange, reply(null, error(-32603, "Internal error: " + safeMessage(failure))));
        }
    }

    private Object dispatch(String method, Map<String, Object> params) {
        return switch (method) {
            case "initialize" -> initialize();
            case "ping" -> Map.of();
            case "tools/list" -> toolsList();
            case "tools/call" -> toolsCall(params);
            case "resources/list" -> resourcesList();
            case "resources/read" -> resourcesRead(params);
            default -> error(-32601, "Method not found: " + method);
        };
    }

    private Map<String, Object> initialize() {
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("protocolVersion", PROTOCOL_VERSION);
        result.put("capabilities", Map.of("tools", Map.of(), "resources", Map.of()));
        result.put("serverInfo", Map.of("name", "mc-ai-plugin-host", "version", "0.1.0"));
        return result;
    }

    private Map<String, Object> toolsList() {
        List<Object> tools = new ArrayList<>();
        for (String name : PluginToolSurface.toolNames()) {
            Map<String, Object> tool = new LinkedHashMap<>();
            tool.put("name", name);
            tool.put("description", "mc-ai plugin management tool: " + name);
            tool.put("inputSchema", Map.of("type", "object", "properties", Map.of()));
            tools.add(tool);
        }
        return Map.of("tools", tools);
    }

    private Map<String, Object> toolsCall(Map<String, Object> params) {
        String name = string(params.get("name"));
        Map<String, Object> args = asMap(params.get("arguments"));
        if (name.isEmpty()) {
            return error(-32602, "Missing tool name");
        }
        try {
            Object result = invoke(name, args);
            return Map.of("content", List.of(Map.of("type", "text", "text", Json.write(result))),
                    "isError", false);
        } catch (IllegalArgumentException badArgs) {
            return Map.of("content", List.of(Map.of("type", "text", "text", safeMessage(badArgs))),
                    "isError", true);
        } catch (IOException | IllegalStateException | io.mcai.api.PluginException failure) {
            surface.log().record(string(args.get("pluginId")), "ERROR", name + ": " + safeMessage(failure));
            return Map.of("content", List.of(Map.of("type", "text", "text", safeMessage(failure))),
                    "isError", true);
        }
    }

    private Object invoke(String name, Map<String, Object> args) throws IOException {
        String id = string(args.get("id")) + string(args.get("pluginId"));
        String hash = string(args.get("contentHash"));
        return switch (name) {
            case "plugin.get_capabilities" -> surface.getCapabilities();
            case "plugin.list" -> surface.operations().list();
            case "plugin.install" -> surface.operations().install(requirePath(args));
            case "plugin.update" -> surface.operations().update(requirePath(args));
            case "plugin.enable" -> { surface.operations().enable(requireId(id)); yield Map.of("enabled", id); }
            case "plugin.disable" -> { surface.operations().disable(requireId(id)); yield Map.of("disabled", id); }
            case "plugin.uninstall" -> { surface.operations().uninstall(requireId(id)); yield Map.of("uninstalled", id); }
            case "plugin.verify" -> surface.verify(requirePath(args));
            case "plugin.check" -> surface.check(requirePath(args));
            case "plugin.create_project" -> surface.createProject(requirePath(args),
                    requireText(string(args.get("pluginId")), "pluginId"),
                    string(args.get("version")).isEmpty() ? "1.0.0" : string(args.get("version")),
                    requireText(string(args.get("packageName")), "packageName"),
                    requireText(string(args.get("className")), "className"),
                    stringList(args.get("permissions")));
            case "plugin.build" -> surface.build(requirePath(args));
            case "plugin.test" -> surface.test(requirePath(args));
            case "plugin.get_errors" -> surface.getErrors(id.isEmpty() ? null : id, intArg(args, "limit", 50));
            case "plugin.request_grant" -> surface.requestGrant(requireId(id));
            case "plugin.get_grants" -> surface.getGrants();
            case "plugin.confirm_grant" -> surface.confirmGrant(requireId(id), requireText(hash, "contentHash"));
            default -> throw new IllegalArgumentException("Unknown tool: " + name);
        };
    }

    private Map<String, Object> resourcesList() {
        Map<String, Object> capabilities = surface.getCapabilities();
        return Map.of("resources", List.of(
                Map.of("uri", "mcai://plugins/capabilities", "name", "Plugin capabilities",
                        "mimeType", "application/json"),
                Map.of("uri", "mcai://plugins/grants", "name", "Plugin grants",
                        "mimeType", "application/json")));
    }

    private Map<String, Object> resourcesRead(Map<String, Object> params) {
        String uri = string(params.get("uri"));
        Object data = switch (uri) {
            case "mcai://plugins/capabilities" -> surface.getCapabilities();
            case "mcai://plugins/grants" -> surface.getGrants();
            default -> null;
        };
        if (data == null) {
            return error(-32602, "Unknown resource: " + uri);
        }
        return Map.of("contents", List.of(Map.of("uri", uri, "mimeType", "application/json",
                "text", Json.write(data))));
    }

    private static Path requirePath(Map<String, Object> args) {
        String path = string(args.get("sourceDir"));
        if (path.isEmpty()) {
            throw new IllegalArgumentException("sourceDir is required");
        }
        return Path.of(path);
    }

    private static String requireId(String id) {
        if (id.isEmpty()) {
            throw new IllegalArgumentException("pluginId is required");
        }
        return id;
    }

    private static String requireText(String value, String field) {
        if (value.isEmpty()) {
            throw new IllegalArgumentException(field + " is required");
        }
        return value;
    }

    private static List<String> stringList(Object value) {
        List<String> list = new ArrayList<>();
        if (value instanceof List<?> raw) {
            for (Object item : raw) {
                list.add(String.valueOf(item));
            }
        }
        return list;
    }

    private static int intArg(Map<String, Object> args, String key, int fallback) {
        Object value = args.get(key);
        if (value instanceof Number number) {
            return Math.max(1, Math.min(256, number.intValue()));
        }
        return fallback;
    }

    private static Map<String, Object> asMap(Object value) {
        return value instanceof Map<?, ?> map ? castMap(map) : Map.of();
    }

    @SuppressWarnings("unchecked")
    private static Map<String, Object> castMap(Map<?, ?> map) {
        return (Map<String, Object>) map;
    }

    private static String string(Object value) {
        return value == null ? "" : String.valueOf(value);
    }

    private static String safeMessage(Throwable failure) {
        String message = failure.getMessage();
        return message == null || message.isEmpty() ? failure.getClass().getSimpleName() : message;
    }

    private static Map<String, Object> error(int code, String message) {
        Map<String, Object> err = new LinkedHashMap<>();
        err.put("code", code);
        err.put("message", message);
        return Map.of("__mcpError", err);
    }

    private static Map<String, Object> reply(Object id, Object payload) {
        Map<String, Object> response = new LinkedHashMap<>();
        response.put("jsonrpc", "2.0");
        response.put("id", id);
        if (payload instanceof Map<?, ?> map && map.containsKey("__mcpError")) {
            response.put("error", map.get("__mcpError"));
        } else {
            response.put("result", payload == null ? Map.of() : payload);
        }
        return response;
    }

    private static byte[] readBounded(InputStream in, int limit) throws IOException {
        byte[] buffer = new byte[limit];
        int size = 0;
        while (size < limit) {
            int read = in.read(buffer, size, limit - size);
            if (read < 0) break;
            size += read;
        }
        if (size == limit && in.read() != -1) {
            return null;
        }
        byte[] out = new byte[size];
        System.arraycopy(buffer, 0, out, 0, size);
        return out;
    }

    private static void sendJson(HttpExchange exchange, Object body) throws IOException {
        send(exchange, 200, Json.write(body));
    }

    private static void send(HttpExchange exchange, int status, String body) throws IOException {
        byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
        exchange.getResponseHeaders().set("Content-Type", "application/json; charset=utf-8");
        exchange.sendResponseHeaders(status, bytes.length == 0 ? -1 : bytes.length);
        if (bytes.length > 0) {
            try (OutputStream out = exchange.getResponseBody()) {
                out.write(bytes);
            }
        } else {
            exchange.close();
        }
    }

    @Override
    public void close() {
        server.stop(0);
    }
}
