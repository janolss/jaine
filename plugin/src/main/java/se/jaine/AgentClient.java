package se.jaine;

import com.fasterxml.jackson.core.JsonFactory;
import com.fasterxml.jackson.core.StreamReadFeature;
import com.fasterxml.jackson.databind.DeserializationFeature;
import com.fasterxml.jackson.databind.ObjectMapper;
import java.io.IOException;
import java.net.URI;
import java.net.URLEncoder;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.time.Duration;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.UUID;
import java.util.function.BooleanSupplier;

/** HTTP client for the JAIne agent. */
public final class AgentClient {

  private static final ObjectMapper JSON = new ObjectMapper(
      JsonFactory.builder().enable(StreamReadFeature.STRICT_DUPLICATE_DETECTION).build())
      .enable(DeserializationFeature.FAIL_ON_TRAILING_TOKENS);

  public record ChatResult(int httpStatus, String sessionId, String reply, List<String> toolsUsed, String error) {}
  public record Provider(boolean enabled, String status, List<String> models) {}
  public record ModelSelection(String provider, String model) {}
  public record Project(String id, String name) {
    @Override public String toString() { return "Projekt: " + name + " [" + id + "]"; }
  }
  public record ProjectCreation(String baseUrl, String token, String name, String key) {
    @Override public String toString() { return "ProjectCreation[redacted]"; }
    public static ProjectCreation start(String name) {
      if (name == null || name.codePoints().noneMatch(c -> !Character.isWhitespace(c) && !Character.isSpaceChar(c))
          || !StandardCharsets.UTF_8.newEncoder().canEncode(name)
          || name.getBytes(StandardCharsets.UTF_8).length > 256)
        throw new IllegalArgumentException("Projektnamnet måste innehålla 1–256 UTF-8-byte.");
      return new ProjectCreation(JaineConfig.agentBaseUrl(), JaineConfig.agentToken(), name,
          UUID.randomUUID().toString());
    }
  }

  public static final class ApiException extends IOException {
    private final int status;
    ApiException(int status) { super("Agent API: HTTP " + status); this.status = status; }
    public int status() { return status; }
  }

  public static final class PreflightException extends IOException {
    PreflightException(String message) { super(message); }
  }

  private final HttpClient http =
      HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(10)).build();

  private Map<?, ?> modelRequest(String path, String body) throws IOException, InterruptedException {
    HttpRequest.Builder builder = HttpRequest.newBuilder(URI.create(JaineConfig.agentBaseUrl() + path))
        .timeout(Duration.ofSeconds(20))
        .header("Authorization", "Bearer " + JaineConfig.agentToken());
    HttpRequest request = body == null ? builder.GET().build()
        : builder.header("Content-Type", "application/json")
            .POST(HttpRequest.BodyPublishers.ofString(body)).build();
    HttpResponse<String> response = http.send(request, HttpResponse.BodyHandlers.ofString());
    if (response.statusCode() < 200 || response.statusCode() >= 300) {
      throw new ApiException(response.statusCode());
    }
    try {
      Object value = JSON.readValue(response.body(), Object.class);
      if (value instanceof Map<?, ?> map) return map;
    } catch (IOException ignored) {
      // The response body is untrusted and must not be included in errors.
    }
    throw new IOException("Ogiltigt svar från agenten");
  }

  public Provider ollamaProvider() throws IOException, InterruptedException {
    Map<?, ?> response = modelRequest("/v1/providers", null);
    if (!(response.get("providers") instanceof List<?> providers)) throw new IOException("Ogiltigt providersvar");
    Map<?, ?> found = null;
    for (Object item : providers) {
      if (item instanceof Map<?, ?> provider && "ollama".equals(provider.get("id"))) {
        if (found != null) throw new IOException("Ogiltigt providersvar");
        found = provider;
      }
    }
    if (found == null) return new Provider(false, "missing", List.of());
    if (!(found.get("enabled") instanceof Boolean enabled) || !(found.get("status") instanceof String status))
      throw new IOException("Ogiltigt providersvar");
    List<String> models = new ArrayList<>();
    Object rawModels = found.get("models");
    if (rawModels instanceof List<?> list) {
      for (Object item : list) {
        if (!(item instanceof String model) || model.isBlank()) throw new IOException("Ogiltigt providersvar");
        models.add(model);
      }
    } else if (rawModels != null) {
      throw new IOException("Ogiltigt providersvar");
    }
    if (enabled && status.equals("reachable") && !(rawModels instanceof List<?>))
      throw new IOException("Ogiltigt providersvar");
    return new Provider(enabled, status, List.copyOf(models));
  }

  public ModelSelection readModel(String sessionId) throws IOException, InterruptedException {
    if (sessionId == null || sessionId.isBlank()) throw new IllegalArgumentException("sessionId saknas");
    Map<?, ?> response = modelRequest("/v1/session/model?sessionId="
        + URLEncoder.encode(sessionId, StandardCharsets.UTF_8), null);
    return parseSelection(response, sessionId);
  }

  public ModelSelection selectModel(String sessionId, String model) throws IOException, InterruptedException {
    if (sessionId == null || sessionId.isBlank() || model == null || model.isBlank())
      throw new IllegalArgumentException("Session eller modell saknas");
    Map<?, ?> response = modelRequest("/v1/session/model", "{\"sessionId\":"
        + jsonString(sessionId) + ",\"provider\":\"ollama\",\"model\":" + jsonString(model) + "}");
    return parseSelection(response, sessionId);
  }

  private ModelSelection parseSelection(Map<?, ?> response, String sessionId) throws IOException {
    if (!sessionId.equals(response.get("sessionId")) || !response.containsKey("provider") || !response.containsKey("model"))
      throw new IOException("Ogiltigt sessionssvar");
    Object provider = response.get("provider"), model = response.get("model");
    if (provider == null && model == null) return null;
    if (provider instanceof String p && !p.isBlank() && model instanceof String m && !m.isBlank())
      return new ModelSelection(p, m);
    throw new IOException("Ogiltigt sessionssvar");
  }

  private static boolean canonicalUuid(Object value) {
    if (!(value instanceof String id)) return false;
    try { return UUID.fromString(id).toString().equals(id); }
    catch (IllegalArgumentException ex) { return false; }
  }

  public List<Project> projects() throws IOException, InterruptedException {
    Map<?, ?> response = modelRequest("/v1/projects", null);
    if (!(response.get("projects") instanceof List<?> list)) throw new IOException("Ogiltigt projektsvar");
    List<Project> projects = new ArrayList<>();
    var ids = new HashSet<String>();
    for (Object item : list) {
      if (!(item instanceof Map<?, ?> project) || !canonicalUuid(project.get("id"))
          || !(project.get("version") instanceof Integer version) || version != 1
          || !(project.get("definition") instanceof Map<?, ?> definition)
          || !(definition.get("name") instanceof String name) || name.isBlank())
        throw new IOException("Ogiltigt projektsvar");
      String id = (String) project.get("id");
      if (!ids.add(id)) throw new IOException("Ogiltigt projektsvar");
      projects.add(new Project(id, name));
    }
    return List.copyOf(projects);
  }

  public Project createProject(ProjectCreation attempt) throws IOException, InterruptedException {
    return createProject(attempt, () -> true);
  }

  Project createProject(ProjectCreation attempt, BooleanSupplier currentContext)
      throws IOException, InterruptedException {
    checkCreationTarget(attempt, currentContext);
    HttpRequest capabilityRequest = HttpRequest.newBuilder(URI.create(attempt.baseUrl() + "/v1/capabilities"))
        .timeout(Duration.ofSeconds(20))
        .header("Authorization", "Bearer " + attempt.token())
        .header("Cache-Control", "no-store")
        .GET().build();
    HttpResponse<String> capabilities;
    try {
      capabilities = http.send(capabilityRequest, HttpResponse.BodyHandlers.ofString());
    } catch (IOException ex) {
      throw new PreflightException("Agentens kapabiliteter kunde inte kontrolleras; inget projekt skickades.");
    } catch (InterruptedException ex) {
      Thread.currentThread().interrupt();
      throw new PreflightException("Kapabilitetskontrollen avbröts; inget projekt skickades.");
    }
    if (capabilities.statusCode() != 200)
      throw new PreflightException("Kapabilitetskontrollen avvisades (HTTP "
          + capabilities.statusCode() + "); inget projekt skickades.");
    try {
      Object value = JSON.readValue(capabilities.body(), Object.class);
      if (!(value instanceof Map<?, ?> map)
          || !(map.get("version") instanceof Integer version) || version != 1
          || !(map.get("projectCreation") instanceof Map<?, ?> creation)
          || !Boolean.TRUE.equals(creation.get("idempotencyKey")))
        throw new PreflightException("Agenten annonserar inte idempotent projektskapande; inget projekt skickades.");
    } catch (PreflightException ex) {
      throw ex;
    } catch (IOException ex) {
      throw new PreflightException("Agentens kapabilitetssvar är ogiltigt; inget projekt skickades.");
    }
    checkCreationTarget(attempt, currentContext);
    HttpRequest request = HttpRequest.newBuilder(URI.create(attempt.baseUrl() + "/v1/projects"))
        .timeout(Duration.ofSeconds(20))
        .header("Authorization", "Bearer " + attempt.token())
        .header("Content-Type", "application/json")
        .header("Idempotency-Key", attempt.key())
        .POST(HttpRequest.BodyPublishers.ofString("{\"name\":" + jsonString(attempt.name())
            + ",\"description\":\"\"}")).build();
    HttpResponse<String> response = http.send(request, HttpResponse.BodyHandlers.ofString());
    if (response.statusCode() != 201) throw new ApiException(response.statusCode());
    try {
      Object value = JSON.readValue(response.body(), Object.class);
      if (value instanceof Map<?, ?> project && canonicalUuid(project.get("id"))
          && project.get("version") instanceof Integer version && version == 1
          && project.get("definition") instanceof Map<?, ?> definition
          && attempt.name().equals(definition.get("name")) && "".equals(definition.get("description")))
        return new Project((String) project.get("id"), attempt.name());
    } catch (IOException ignored) {
      // The response body is untrusted and must not be included in errors.
    }
    throw new IOException("Ogiltigt projektsvar");
  }

  private void checkCreationTarget(ProjectCreation attempt, BooleanSupplier currentContext)
      throws PreflightException {
    if (!attempt.baseUrl().equals(JaineConfig.agentBaseUrl())
        || !attempt.token().equals(JaineConfig.agentToken()))
      throw new PreflightException("Agentens adress eller token har ändrats; inget projekt skickades.");
    if (!currentContext.getAsBoolean())
      throw new PreflightException("Kontexten har ändrats; inget projekt skickades.");
  }

  public String readProject(String sessionId) throws IOException, InterruptedException {
    if (sessionId == null || sessionId.isBlank()) throw new IllegalArgumentException("sessionId saknas");
    return parseProject(modelRequest("/v1/session/project?sessionId="
        + URLEncoder.encode(sessionId, StandardCharsets.UTF_8), null), sessionId);
  }

  public String bindProject(String sessionId, String projectId) throws IOException, InterruptedException {
    if (sessionId == null || sessionId.isBlank() || !canonicalUuid(projectId))
      throw new IllegalArgumentException("Session eller projekt saknas");
    return parseProject(modelRequest("/v1/session/project", "{\"sessionId\":"
        + jsonString(sessionId) + ",\"projectId\":" + jsonString(projectId) + "}"), sessionId);
  }

  private String parseProject(Map<?, ?> response, String sessionId) throws IOException {
    Object id = response.get("projectId");
    if (!sessionId.equals(response.get("sessionId")) || !response.containsKey("projectId")
        || (id != null && !canonicalUuid(id))) throw new IOException("Ogiltigt sessionssvar");
    return (String) id;
  }

  public ChatResult chat(String message, String sessionId, String repositoryId, String repositoryName)
      throws IOException, InterruptedException {
    String body =
        "{"
            + (sessionId != null && !sessionId.isBlank()
                ? "\"sessionId\":" + jsonString(sessionId) + ","
                : "")
            + "\"message\":"
            + jsonString(message)
            + ","
            + "\"context\":{"
            + "\"repositoryId\":"
            + jsonString(repositoryId)
            + (repositoryName != null && !repositoryName.isBlank()
                ? ",\"repositoryName\":" + jsonString(repositoryName)
                : "")
            + "}"
            + "}";

    HttpRequest req =
        HttpRequest.newBuilder(URI.create(JaineConfig.agentBaseUrl() + "/v1/chat"))
            .timeout(Duration.ofSeconds(180))
            .header("Authorization", "Bearer " + JaineConfig.agentToken())
            .header("Content-Type", "application/json")
            .POST(HttpRequest.BodyPublishers.ofString(body))
            .build();

    HttpResponse<String> res = http.send(req, HttpResponse.BodyHandlers.ofString());
    String json = Objects.requireNonNullElse(res.body(), "");
    return new ChatResult(
        res.statusCode(),
        extractString(json, "sessionId"),
        extractString(json, "reply"),
        extractStringArray(json, "toolsUsed"),
        extractNullableString(json, "error"));
  }

  public boolean healthOk() {
    try {
      HttpRequest req =
          HttpRequest.newBuilder(URI.create(JaineConfig.agentBaseUrl() + "/health"))
              .timeout(Duration.ofSeconds(3))
              .GET()
              .build();
      HttpResponse<String> res = http.send(req, HttpResponse.BodyHandlers.ofString());
      return res.statusCode() == 200 && res.body() != null && res.body().contains("\"ok\":true");
    } catch (Exception e) {
      return false;
    }
  }

  static String jsonString(String s) {
    StringBuilder sb = new StringBuilder("\"");
    for (int i = 0; i < s.length(); i++) {
      char c = s.charAt(i);
      switch (c) {
        case '\\' -> sb.append("\\\\");
        case '"' -> sb.append("\\\"");
        case '\n' -> sb.append("\\n");
        case '\r' -> sb.append("\\r");
        case '\t' -> sb.append("\\t");
        default -> {
          if (c < 0x20) {
            sb.append(String.format("\\u%04x", (int) c));
          } else {
            sb.append(c);
          }
        }
      }
    }
    return sb.append('"').toString();
  }

  static String extractString(String json, String key) {
    String v = extractNullableString(json, key);
    return v == null ? "" : v;
  }

  static String extractNullableString(String json, String key) {
    String needle = "\"" + key + "\"";
    int i = json.indexOf(needle);
    if (i < 0) {
      return null;
    }
    int colon = json.indexOf(':', i + needle.length());
    if (colon < 0) {
      return null;
    }
    int p = colon + 1;
    while (p < json.length() && Character.isWhitespace(json.charAt(p))) {
      p++;
    }
    if (p >= json.length()) {
      return null;
    }
    if (json.startsWith("null", p)) {
      return null;
    }
    if (json.charAt(p) != '"') {
      return null;
    }
    StringBuilder out = new StringBuilder();
    boolean esc = false;
    for (int j = p + 1; j < json.length(); j++) {
      char c = json.charAt(j);
      if (esc) {
        out.append(
            switch (c) {
              case 'n' -> '\n';
              case 'r' -> '\r';
              case 't' -> '\t';
              case '"' -> '"';
              case '\\' -> '\\';
              default -> c;
            });
        esc = false;
      } else if (c == '\\') {
        esc = true;
      } else if (c == '"') {
        return out.toString();
      } else {
        out.append(c);
      }
    }
    return out.toString();
  }

  static List<String> extractStringArray(String json, String key) {
    List<String> list = new ArrayList<>();
    String needle = "\"" + key + "\"";
    int i = json.indexOf(needle);
    if (i < 0) {
      return list;
    }
    int lb = json.indexOf('[', i + needle.length());
    int rb = json.indexOf(']', lb);
    if (lb < 0 || rb < 0) {
      return list;
    }
    String inner = json.substring(lb + 1, rb);
    int p = 0;
    while (p < inner.length()) {
      int q1 = inner.indexOf('"', p);
      if (q1 < 0) {
        break;
      }
      StringBuilder s = new StringBuilder();
      boolean esc = false;
      int j = q1 + 1;
      for (; j < inner.length(); j++) {
        char c = inner.charAt(j);
        if (esc) {
          s.append(c);
          esc = false;
        } else if (c == '\\') {
          esc = true;
        } else if (c == '"') {
          list.add(s.toString());
          p = j + 1;
          break;
        } else {
          s.append(c);
        }
      }
      if (j >= inner.length()) {
        break;
      }
    }
    return list;
  }
}
