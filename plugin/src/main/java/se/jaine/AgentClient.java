package se.jaine;

import com.fasterxml.jackson.core.JsonFactory;
import com.fasterxml.jackson.core.StreamReadFeature;
import com.fasterxml.jackson.databind.DeserializationFeature;
import com.fasterxml.jackson.databind.ObjectMapper;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.net.URI;
import java.net.URLEncoder;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.net.http.HttpTimeoutException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.channels.FileChannel;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.CodingErrorAction;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.time.Duration;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.UUID;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionStage;
import java.util.concurrent.Flow;
import java.util.function.BooleanSupplier;

/** HTTP client for the JAIne agent. */
public final class AgentClient {

  private static final ObjectMapper JSON = new ObjectMapper(
      JsonFactory.builder().enable(StreamReadFeature.STRICT_DUPLICATE_DETECTION).build())
      .enable(DeserializationFeature.FAIL_ON_TRAILING_TOKENS);

  public record ChatResult(int httpStatus, String sessionId, String reply, List<String> toolsUsed, String error) {}
  public record Provider(String id, boolean enabled, String status, List<String> models) {}
  public record ModelSelection(String provider, String model) {}
  public record CreatedSession(String sessionId, String provider, String model) {}
  /** {@code name} is what the agent says users should see; older agents send none. */
  public record AvailableProvider(String id, String name, boolean enabled, boolean requiresLogin) {
    @Override public String toString() { return name; }
  }
  public record AvailableModel(String id, String name, Object metadata) {
    @Override public String toString() { return name; }
  }
  static String modelMetadata(AvailableModel model) throws IOException {
    return JSON.writerWithDefaultPrettyPrinter().writeValueAsString(model.metadata());
  }
  /** What the agent knows about the 2c8 connection and the sign-in of each provider. */
  record ProviderStatus(String id, boolean requiresLogin, String login) {}
  record AgentSettings(boolean twoC8Connected, String twoC8State, String twoC8Address,
      List<ProviderStatus> providers) {}
  /** A chat the agent has saved for a repository. */
  record SavedChat(String id, String title, String provider, String model, long updated, int turns) {
    @Override public String toString() {
      return title + "  (" + provider + " / " + model + ", " + turns + " meddelanden)";
    }
  }
  record OpenedChat(String sessionId, String provider, String model, String chatId,
      List<HistoryTurn> turns) {
    @Override public String toString() { return "OpenedChat[redacted]"; }
  }
  public record Project(String id, String name) {
    @Override public String toString() { return "Projekt: " + name + " [" + id + "]"; }
  }
  public record ArtifactSummary(String name, String revision) {
    @Override public String toString() { return name + " [" + revision + "]"; }
  }
  public record ArtifactPage(List<String> revisions, String nextCursor) {}
  public record Artifact(String projectId, String name, String revision, String text) {
    @Override public String toString() { return "Artifact[redacted]"; }
  }
  public record SourceSummary(String sourceId) {
    @Override public String toString() { return sourceId; }
  }
  public record SourcePage(List<SourceSummary> sources, String nextCursor) {}
  public record Source(String projectId, String sourceId, String sha256, String text) {
    @Override public String toString() { return "Source[redacted]"; }
  }
  record SourceImportAttempt(AgentTarget target, String projectId, String sourceId, String text) {
    @Override public String toString() { return "SourceImportAttempt[redacted]"; }

    static SourceImportAttempt create(AgentTarget target, String projectId, String text) {
      if (target == null || !canonicalUuid(projectId) || text == null
          || !StandardCharsets.UTF_8.newEncoder().canEncode(text)
          || text.getBytes(StandardCharsets.UTF_8).length > MAX_SOURCE_BYTES)
        throw new IllegalArgumentException("Ogiltig källtext eller projektkoppling");
      return new SourceImportAttempt(target, projectId, UUID.randomUUID().toString(), text);
    }
  }
  public record HistoryTurn(String role, String content) {
    @Override public String toString() { return "HistoryTurn[redacted]"; }
  }
  record HistoryPage(List<HistoryTurn> turns, String nextCursor) {
    @Override public String toString() { return "HistoryPage[redacted]"; }
  }
  record SessionPage(List<String> sessionIds, String nextCursor) {}
  record AgentTarget(String baseUrl, String token) {
    @Override public String toString() { return "AgentTarget[redacted]"; }
    static AgentTarget current() {
      JaineConfig.AgentConnection connection = JaineConfig.connection();
      return new AgentTarget(connection.baseUrl(), connection.token());
    }
    boolean isCurrent() { return equals(current()); }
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
      HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(10))
          .followRedirects(HttpClient.Redirect.NEVER).build();
  private final Duration artifactTimeout;

  public AgentClient() { this(Duration.ofSeconds(20)); }
  AgentClient(Duration artifactTimeout) { this.artifactTimeout = Objects.requireNonNull(artifactTimeout); }

  private Map<?, ?> modelRequest(String path, String body) throws IOException, InterruptedException {
    return modelRequest(AgentTarget.current(), path, body);
  }

  private Map<?, ?> modelRequest(AgentTarget target, String path, String body) throws IOException, InterruptedException {
    // Outlasts the agent's 30 s provider check plus cleanup, so a slow success is not reported as failure.
    HttpRequest.Builder builder = HttpRequest.newBuilder(URI.create(target.baseUrl() + path))
        .timeout(Duration.ofSeconds(45))
        .header("Authorization", "Bearer " + target.token());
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

  public Provider provider(String providerId) throws IOException, InterruptedException {
    AgentTarget target = AgentTarget.current();
    Map<?, ?> response = modelRequest(target, "/v1/providers", null);
    if (!(response.get("providers") instanceof List<?> providers)) throw new IOException("Ogiltigt providersvar");
    Map<?, ?> found = null;
    for (Object item : providers) {
      if (item instanceof Map<?, ?> provider && provider.get("id") instanceof String id
          && (providerId == null || providerId.equals(id))) {
        if (found != null) throw new IOException("Ogiltigt providersvar");
        found = provider;
        if (providerId == null) break;
      }
    }
    if (found == null) return null;
    String id = (String) found.get("id");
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
    } else if (enabled && !"unavailable".equals(status) && !"not_checked".equals(status)) {
      for (AvailableModel model : providerModels(target, id)) models.add(model.id());
      status = "reachable";
    }
    return new Provider(id, enabled, status, List.copyOf(models));
  }

  List<AvailableProvider> providers(AgentTarget target) throws IOException, InterruptedException {
    Map<?, ?> response = modelRequest(target, "/v1/providers", null);
    if (!(response.get("providers") instanceof List<?> list)) throw new IOException("Ogiltigt providersvar");
    List<AvailableProvider> result = new ArrayList<>();
    HashSet<String> ids = new HashSet<>();
    for (Object item : list) {
      if (!(item instanceof Map<?, ?> provider) || !(provider.get("id") instanceof String id)
          || id.isBlank() || !ids.add(id) || !(provider.get("enabled") instanceof Boolean enabled)
          || !(provider.get("requiresLogin") instanceof Boolean requiresLogin))
        throw new IOException("Ogiltigt providersvar");
      String name = provider.get("name") instanceof String text && !text.isBlank() ? text
          : "copilot-2c8-grounded".equals(id) ? "GitHub Copilot" : id;
      result.add(new AvailableProvider(id, name, enabled, requiresLogin));
    }
    return List.copyOf(result);
  }

  /** The shared settings. The agent never sends the 2c8 key. */
  AgentSettings settings(AgentTarget target) throws IOException, InterruptedException {
    Map<?, ?> response = modelRequest(target, "/v1/settings", null);
    if (!(response.get("twoC8") instanceof Map<?, ?> twoC8)
        || !(response.get("providers") instanceof List<?> list))
      throw new IOException("Ogiltigt inställningssvar");
    List<ProviderStatus> providers = new ArrayList<>();
    for (Object item : list) {
      if (!(item instanceof Map<?, ?> provider) || !(provider.get("id") instanceof String id) || id.isBlank()
          || !(provider.get("requiresLogin") instanceof Boolean requiresLogin)
          || !(provider.get("login") instanceof String login)
          || !List.of("not_started", "pending", "ready", "failed").contains(login))
        throw new IOException("Ogiltigt inställningssvar");
      providers.add(new ProviderStatus(id, requiresLogin, login));
    }
    Object address = twoC8.get("baseUrl");
    Object state = twoC8.get("state");
    return new AgentSettings(Boolean.TRUE.equals(twoC8.get("connected")),
        state instanceof String value ? value : "unknown",
        address instanceof String value ? value : null, List.copyOf(providers));
  }

  /** The chats saved for the repository on the connected 2c8 address, newest first. */
  List<SavedChat> savedChats(AgentTarget target, String repositoryId) throws IOException, InterruptedException {
    if (!canonicalUuid(repositoryId)) throw new IllegalArgumentException("Ogiltigt repo");
    Map<?, ?> response = modelRequest(target, "/v1/chats?repositoryId=" + repositoryId, null);
    if (!(response.get("chats") instanceof List<?> list) || list.size() > 100)
      throw new IOException("Ogiltig chattlista");
    List<SavedChat> chats = new ArrayList<>();
    HashSet<String> ids = new HashSet<>();
    for (Object item : list) {
      if (!(item instanceof Map<?, ?> chat) || !(chat.get("id") instanceof String id) || id.isBlank()
          || id.length() > 128 || !ids.add(id) || !(chat.get("title") instanceof String title)
          || !(chat.get("provider") instanceof String provider) || provider.isBlank()
          || !(chat.get("model") instanceof String model) || model.isBlank()
          || !(chat.get("updated") instanceof Number updated)
          || !(chat.get("turns") instanceof Number turns))
        throw new IOException("Ogiltig chattlista");
      chats.add(new SavedChat(id, title, provider, model, updated.longValue(), turns.intValue()));
    }
    chats.sort(java.util.Comparator.comparingLong(SavedChat::updated).reversed());
    return List.copyOf(chats);
  }

  /** Continues a saved chat in a new session with the provider and model it was held with. */
  OpenedChat openSavedChat(AgentTarget target, String repositoryId, SavedChat chat)
      throws IOException, InterruptedException {
    if (!canonicalUuid(repositoryId) || chat == null) throw new IllegalArgumentException("Ogiltig chatt");
    Map<?, ?> response = modelRequest(target, "/v1/chats/" + URLEncoder.encode(chat.id(), StandardCharsets.UTF_8)
        + "/open", "{\"model\":" + jsonString(chat.model()) + "}");
    if (!(response.get("sessionId") instanceof String sessionId) || sessionId.isBlank()
        || !chat.provider().equals(response.get("provider")) || !chat.model().equals(response.get("model"))
        || !repositoryId.equals(response.get("repositoryId")) || !(response.get("chatId") instanceof String chatId)
        || !(response.get("turns") instanceof List<?> turns) || turns.size() > 256)
      throw new IOException("Ogiltigt chattsvar");
    List<HistoryTurn> result = new ArrayList<>();
    for (Object turn : turns) {
      // The agent saves the roles as User and Assistant.
      if (!(turn instanceof Map<?, ?> entry) || !(entry.get("role") instanceof String role)
          || !(entry.get("content") instanceof String content)
          || !(role.equals("User") || role.equals("Assistant")))
        throw new IOException("Ogiltigt chattsvar");
      result.add(new HistoryTurn(role.equals("User") ? "user" : "assistant", content));
    }
    return new OpenedChat(sessionId, chat.provider(), chat.model(), chatId, List.copyOf(result));
  }

  private static String providerPath(String provider) {
    if (provider == null || provider.isBlank()) throw new IllegalArgumentException("Provider saknas");
    return "/v1/providers/" + URLEncoder.encode(provider, StandardCharsets.UTF_8);
  }

  List<AvailableModel> providerModels(AgentTarget target, String provider) throws IOException, InterruptedException {
    Map<?, ?> response = modelRequest(target, providerPath(provider) + "/models", null);
    if (!(response.get("models") instanceof List<?> list)) throw new IOException("Ogiltigt modellsvar");
    List<AvailableModel> result = new ArrayList<>();
    HashSet<String> ids = new HashSet<>();
    for (Object item : list) {
      if (!(item instanceof Map<?, ?> model) || !(model.get("id") instanceof String id) || id.isBlank()
          || !ids.add(id) || !(model.get("name") instanceof String name) || name.isBlank()
          || !model.containsKey("metadata")) throw new IOException("Ogiltigt modellsvar");
      result.add(new AvailableModel(id, name, model.get("metadata")));
    }
    return List.copyOf(result);
  }

  void beginProviderLogin(AgentTarget target, String provider) throws IOException, InterruptedException {
    modelRequest(target, providerPath(provider) + "/login", "{}");
  }

  String providerLoginStatus(AgentTarget target, String provider) throws IOException, InterruptedException {
    Object status = modelRequest(target, providerPath(provider) + "/login", null).get("status");
    if (status instanceof String value && List.of("not_started", "pending", "ready", "failed").contains(value))
      return value;
    throw new IOException("Ogiltigt inloggningssvar");
  }

  CreatedSession createProviderSession(AgentTarget target, String repositoryId, String provider, String model,
      BooleanSupplier currentContext)
      throws IOException, InterruptedException {
    if (!canonicalUuid(repositoryId) || provider == null || provider.isBlank() || model == null || model.isBlank())
      throw new IllegalArgumentException("Repo, provider eller modell saknas");
    if (!target.isCurrent() || !currentContext.getAsBoolean())
      throw new PreflightException("Kontexten har ändrats; ingen session skapades.");
    Map<?, ?> response = modelRequest(target, "/v1/sessions", "{\"repositoryId\":" + jsonString(repositoryId)
        + ",\"provider\":" + jsonString(provider) + ",\"model\":" + jsonString(model)
        + ",\"authMode\":\"server\"}");
    if (!(response.get("sessionId") instanceof String sessionId) || sessionId.isBlank()
        || !provider.equals(response.get("provider")) || !model.equals(response.get("model")))
      throw new IOException("Ogiltigt sessionssvar");
    return new CreatedSession(sessionId, provider, model);
  }

  /** How far the running answer of a chat has come: the same data as the web chat shows. */
  public Map<?, ?> chatProgress(String sessionId) throws IOException, InterruptedException {
    if (sessionId == null || sessionId.isBlank()) throw new IllegalArgumentException("sessionId saknas");
    return modelRequest("/v1/chat/progress?sessionId=" + URLEncoder.encode(sessionId, StandardCharsets.UTF_8), null);
  }

  public ModelSelection readModel(String sessionId) throws IOException, InterruptedException {
    if (sessionId == null || sessionId.isBlank()) throw new IllegalArgumentException("sessionId saknas");
    Map<?, ?> response = modelRequest("/v1/session/model?sessionId="
        + URLEncoder.encode(sessionId, StandardCharsets.UTF_8), null);
    return parseSelection(response, sessionId);
  }

  public ModelSelection selectModel(String sessionId, String provider, String model) throws IOException, InterruptedException {
    if (sessionId == null || sessionId.isBlank() || provider == null || provider.isBlank() || model == null || model.isBlank())
      throw new IllegalArgumentException("Session eller modell saknas");
    Map<?, ?> response = modelRequest("/v1/session/model", "{\"sessionId\":"
        + jsonString(sessionId) + ",\"provider\":" + jsonString(provider) + ",\"model\":" + jsonString(model) + "}");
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

  private static boolean artifactName(Object value) {
    return value instanceof String name && name.matches("[A-Za-z0-9][A-Za-z0-9._-]{0,63}");
  }

  private static final int MAX_ARTIFACT_RESPONSE = 128 * 1024;
  private static final int MAX_SOURCE_PAGE_RESPONSE = 16 * 1024;
  static final int MAX_SOURCE_BYTES = 1024 * 1024;
  private static final int MAX_SOURCE_RESPONSE = MAX_SOURCE_BYTES * 6 + 1024;
  private static final int MAX_LEGACY_ARTIFACTS = 512;
  private static final int ARTIFACT_PAGE_SIZE = 50;
  private static final int HISTORY_PAGE_SIZE = 50;
  private static final int SOURCE_PAGE_SIZE = 100;

  private static final class ArtifactResponseTooLargeException extends IOException {}
  private static final class InvalidArtifactResponseException extends IOException {}
  static final class SourceFileException extends IOException {
    SourceFileException(String message) { super(message); }
  }
  static final class SourceImportPreflightException extends IOException {
    SourceImportPreflightException() { super("Importen stoppades före överföring"); }
  }
  static final class SourceResponseTooLargeException extends IOException {
    SourceResponseTooLargeException() { super("Källsvaret är för stort"); }
  }
  static final class ArtifactTransportException extends IOException {
    ArtifactTransportException() { super("Anslutningen till agenten misslyckades"); }
  }

  private static final class StatusOnlyBody implements HttpResponse.BodySubscriber<byte[]> {
    public CompletionStage<byte[]> getBody() { return CompletableFuture.completedFuture(new byte[0]); }
    public void onSubscribe(Flow.Subscription value) { value.cancel(); }
    public void onNext(List<ByteBuffer> buffers) {}
    public void onError(Throwable error) {}
    public void onComplete() {}
  }

  private static final class LimitedBody implements HttpResponse.BodySubscriber<byte[]> {
    private final CompletableFuture<byte[]> result = new CompletableFuture<>();
    private final ByteArrayOutputStream bytes = new ByteArrayOutputStream();
    private final int limit;
    private final IOException tooLarge;
    private Flow.Subscription subscription;
    LimitedBody(int limit, IOException tooLarge) { this.limit = limit; this.tooLarge = tooLarge; }
    public CompletionStage<byte[]> getBody() { return result; }
    public void onSubscribe(Flow.Subscription value) { subscription = value; value.request(1); }
    public void onNext(List<ByteBuffer> buffers) {
      for (ByteBuffer buffer : buffers) {
        if (buffer.remaining() > limit - bytes.size()) {
          subscription.cancel();
          result.completeExceptionally(tooLarge);
          return;
        }
        byte[] chunk = new byte[buffer.remaining()];
        buffer.get(chunk);
        bytes.writeBytes(chunk);
      }
      subscription.request(1);
    }
    public void onError(Throwable error) { result.completeExceptionally(error); }
    public void onComplete() { result.complete(bytes.toByteArray()); }
  }

  private Map<?, ?> artifactRequest(AgentTarget target, String path) throws IOException, InterruptedException {
    if (!target.isCurrent()) throw new IOException("Agentens konfiguration har ändrats");
    HttpRequest request = HttpRequest.newBuilder(URI.create(target.baseUrl() + path))
        .timeout(artifactTimeout).header("Authorization", "Bearer " + target.token())
        .header("Cache-Control", "no-store").GET().build();
    HttpResponse<byte[]> response;
    try {
      response = http.send(request, info -> info.statusCode() == 200
          ? new LimitedBody(MAX_ARTIFACT_RESPONSE, new ArtifactResponseTooLargeException())
          : new StatusOnlyBody());
    } catch (IOException ex) {
      for (Throwable cause = ex; cause != null; cause = cause.getCause()) {
        if (cause instanceof ArtifactResponseTooLargeException) throw new ArtifactResponseTooLargeException();
      }
      if (ex instanceof HttpTimeoutException) throw new HttpTimeoutException("Agentens tidsgräns överskreds");
      throw new ArtifactTransportException();
    }
    if (response.statusCode() != 200) throw new ApiException(response.statusCode());
    try {
      String json = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(response.body())).toString();
      Object value = JSON.readValue(json, Object.class);
      if (value instanceof Map<?, ?> map) return map;
    } catch (IOException ignored) {
      // Do not expose untrusted response bodies.
    }
    throw new InvalidArtifactResponseException();
  }

  private Map<?, ?> sourceRequest(AgentTarget target, String path, int responseLimit)
      throws IOException, InterruptedException {
    if (!target.isCurrent()) throw new IOException("Agentens konfiguration har ändrats");
    HttpRequest request = HttpRequest.newBuilder(URI.create(target.baseUrl() + path))
        .timeout(artifactTimeout).header("Authorization", "Bearer " + target.token())
        .header("Cache-Control", "no-store").GET().build();
    HttpResponse<byte[]> response;
    try {
      response = http.send(request, info -> info.statusCode() == 200
          ? new LimitedBody(responseLimit, new SourceResponseTooLargeException())
          : new StatusOnlyBody());
    } catch (IOException ex) {
      for (Throwable cause = ex; cause != null; cause = cause.getCause()) {
        if (cause instanceof SourceResponseTooLargeException) throw new SourceResponseTooLargeException();
      }
      if (ex instanceof HttpTimeoutException) throw new HttpTimeoutException("Agentens tidsgräns överskreds");
      throw new ArtifactTransportException();
    }
    if (response.statusCode() != 200) throw new ApiException(response.statusCode());
    try {
      String json = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(response.body())).toString();
      Object value = JSON.readValue(json, Object.class);
      if (value instanceof Map<?, ?> map) return map;
    } catch (IOException ignored) {
      // Do not expose untrusted response bodies.
    }
    throw new IOException("Ogiltigt källsvar");
  }

  static String readLocalSource(Path path) throws IOException {
    try {
      BasicFileAttributes attributes =
          Files.readAttributes(path, BasicFileAttributes.class, LinkOption.NOFOLLOW_LINKS);
      if (!attributes.isRegularFile()) throw new SourceFileException("Välj en vanlig lokal fil.");
      if (attributes.size() > MAX_SOURCE_BYTES) throw new SourceFileException("Källfilen är större än 1 MiB.");
      try (FileChannel channel = FileChannel.open(path, StandardOpenOption.READ, LinkOption.NOFOLLOW_LINKS)) {
        long length = channel.size();
        if (length != attributes.size() || length > MAX_SOURCE_BYTES)
          throw new SourceFileException("Källfilen ändrades eller är större än 1 MiB.");
        ByteBuffer bytes = ByteBuffer.allocate((int) length);
        while (bytes.hasRemaining()) {
          if (channel.read(bytes) < 0) throw new SourceFileException("Källfilen ändrades under läsning.");
        }
        BasicFileAttributes after =
            Files.readAttributes(path, BasicFileAttributes.class, LinkOption.NOFOLLOW_LINKS);
        if (channel.size() != length || !after.isRegularFile() || after.size() != length
            || !Objects.equals(attributes.fileKey(), after.fileKey())
            || !attributes.lastModifiedTime().equals(after.lastModifiedTime()))
          throw new SourceFileException("Källfilen ändrades under läsning.");
        bytes.flip();
        try {
          return StandardCharsets.UTF_8.newDecoder()
              .onMalformedInput(CodingErrorAction.REPORT)
              .onUnmappableCharacter(CodingErrorAction.REPORT)
              .decode(bytes).toString();
        } catch (CharacterCodingException ex) {
          throw new SourceFileException("Källfilen är inte giltig UTF-8.");
        }
      }
    } catch (SourceFileException ex) {
      throw ex;
    } catch (IOException | SecurityException ex) {
      throw new SourceFileException("Källfilen kunde inte läsas.");
    }
  }

  SessionPage repositorySessions(AgentTarget target, String repositoryId, String after)
      throws IOException, InterruptedException {
    if (!canonicalUuid(repositoryId) || (after != null && !canonicalUuid(after)))
      throw new IllegalArgumentException("Ogiltigt repo eller sidmarkör");
    Map<?, ?> map = artifactRequest(target, "/v1/session/repository-sessions?repositoryId="
        + repositoryId + (after == null ? "" : "&after=" + after));
    if (!repositoryId.equals(map.get("repositoryId"))
        || !(map.get("sessionIds") instanceof List<?> ids) || ids.size() > 100
        || !map.containsKey("nextCursor"))
      throw new IOException("Ogiltig sessionslista");
    List<String> result = new ArrayList<>();
    String previous = after;
    for (Object item : ids) {
      if (!canonicalUuid(item) || (previous != null && previous.compareTo((String) item) >= 0))
        throw new IOException("Ogiltig sessionslista");
      previous = (String) item;
      result.add(previous);
    }
    Object cursor = map.get("nextCursor");
    if (cursor != null && (ids.size() != 100 || !cursor.equals(previous)))
      throw new IOException("Ogiltig sessionslista");
    return new SessionPage(List.copyOf(result), (String) cursor);
  }

  List<HistoryTurn> repositoryHistory(AgentTarget target, String sessionId, String repositoryId)
      throws IOException, InterruptedException {
    return historyTurns(historyRequest(target, sessionId, repositoryId, false, null), sessionId, repositoryId);
  }

  private static int historyCursorOffset(String cursor) {
    if (cursor == null) return 0;
    String[] parts = cursor.split(":", -1);
    if (parts.length != 2 || !canonicalUuid(parts[0]) || !parts[1].matches("[1-9][0-9]{0,2}"))
      throw new IllegalArgumentException("Ogiltig sidmarkör");
    int offset = Integer.parseInt(parts[1]);
    if (offset > 256 || offset % 16 != 0) throw new IllegalArgumentException("Ogiltig sidmarkör");
    return offset;
  }

  HistoryPage repositoryHistoryPage(AgentTarget target, String sessionId, String repositoryId, String after)
      throws IOException, InterruptedException {
    int offset = historyCursorOffset(after);
    if (offset >= 256) throw new IllegalArgumentException("Visningsgränsen har nåtts");
    Map<?, ?> map = historyRequest(target, sessionId, repositoryId, true, after);
    List<HistoryTurn> turns = historyTurns(map, sessionId, repositoryId);
    if (offset + turns.size() > 256 || (after != null && turns.isEmpty()) || !map.containsKey("nextCursor"))
      throw new IOException("Ogiltig historiksida");
    Object next = map.get("nextCursor");
    if (next != null) {
      if (!(next instanceof String cursor)) throw new IOException("Ogiltig historiksida");
      try {
        int nextOffset = historyCursorOffset(cursor);
        if (turns.size() != 16 || nextOffset != offset + turns.size()
            || (after != null && !cursor.substring(0, 36).equals(after.substring(0, 36))))
          throw new IOException("Ogiltig historiksida");
      } catch (IllegalArgumentException ex) {
        throw new IOException("Ogiltig historiksida");
      }
    }
    return new HistoryPage(turns, (String) next);
  }

  private Map<?, ?> historyRequest(AgentTarget target, String sessionId, String repositoryId,
      boolean paged, String after) throws IOException, InterruptedException {
    if (sessionId == null || sessionId.isBlank() || sessionId.length() > 256 || !canonicalUuid(repositoryId))
      throw new IllegalArgumentException("Ogiltig session eller repo");
    if (!target.isCurrent()) throw new IOException("Agentens konfiguration har ändrats");
    HttpRequest request = HttpRequest.newBuilder(URI.create(target.baseUrl()
        + (paged ? "/v1/session/repository-history-pages?sessionId=" : "/v1/session/repository-history?sessionId=")
        + URLEncoder.encode(sessionId, StandardCharsets.UTF_8)
        + "&repositoryId=" + repositoryId
        + (after == null ? "" : "&after=" + URLEncoder.encode(after, StandardCharsets.UTF_8))))
        .timeout(Duration.ofSeconds(20)).header("Authorization", "Bearer " + target.token())
        .header("Cache-Control", "no-store").GET().build();
    HttpResponse<byte[]> response = http.send(request, info -> info.statusCode() == 200
        ? new LimitedBody(1024 * 1024, new IOException("Agentsvaret är för stort"))
        : new StatusOnlyBody());
    if (response.statusCode() != 200) throw new ApiException(response.statusCode());
    try {
      String json = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(response.body())).toString();
      Object value = JSON.readValue(json, Object.class);
      if (value instanceof Map<?, ?> map) return map;
    } catch (IOException ignored) {
      // Do not expose untrusted response bodies.
    }
    throw new IOException("Ogiltig sessionshistorik");
  }

  private static List<HistoryTurn> historyTurns(Map<?, ?> map, String sessionId, String repositoryId)
      throws IOException {
    if (!sessionId.equals(map.get("sessionId"))
        || !repositoryId.equals(map.get("repositoryId"))
        || !(map.get("turns") instanceof List<?> turns) || turns.size() > 16)
      throw new IOException("Ogiltig sessionshistorik");
    List<HistoryTurn> result = new ArrayList<>();
    for (Object turn : turns) {
      if (!(turn instanceof Map<?, ?> entry) || !(entry.get("role") instanceof String role)
          || !(role.equals("user") || role.equals("assistant"))
          || !(entry.get("content") instanceof String content))
        throw new IOException("Ogiltig sessionshistorik");
      String base = content.endsWith("\n…[truncated]")
          ? content.substring(0, content.length() - "\n…[truncated]".length()) : content;
      if (base.length() > 6000) throw new IOException("Ogiltig sessionshistorik");
      result.add(new HistoryTurn(role, content));
    }
    return List.copyOf(result);
  }

  String artifactProject(AgentTarget target, String sessionId) throws IOException, InterruptedException {
    if (sessionId == null || sessionId.isBlank()) throw new IllegalArgumentException("sessionId saknas");
    return parseProject(artifactRequest(target, "/v1/session/project?sessionId="
        + URLEncoder.encode(sessionId, StandardCharsets.UTF_8)), sessionId);
  }

  record ArtifactListPage(List<ArtifactSummary> artifacts, String nextCursor, boolean legacy) {}

  static final class LegacyArtifactListException extends IOException {
    LegacyArtifactListException() {
      super("Den äldre agentens lista kunde inte läsas; högst 512 artefakter och 128 KiB stöds.");
    }
  }

  ArtifactListPage artifacts(AgentTarget target, String projectId, String after)
      throws IOException, InterruptedException {
    if (!canonicalUuid(projectId)) throw new IllegalArgumentException("Ogiltigt projekt");
    if (after != null && !artifactName(after)) throw new IllegalArgumentException("Ogiltig sidmarkör");
    Map<?, ?> response;
    try {
      response = artifactRequest(target, "/v1/projects/" + projectId + "/artifact-pages?limit="
          + ARTIFACT_PAGE_SIZE + (after == null ? "" : "&after=" + after));
    } catch (ApiException ex) {
      if (ex.status() != 404 || after != null) throw ex;
      return legacyArtifacts(target, projectId);
    }
    if (!(response.get("artifacts") instanceof List<?> list) || list.size() > ARTIFACT_PAGE_SIZE
        || !response.containsKey("next_cursor"))
      throw new IOException("Ogiltig eller för stor artefaktlista");
    List<ArtifactSummary> result = new ArrayList<>();
    String previous = after;
    for (Object item : list) {
      if (!(item instanceof Map<?, ?> entry) || !artifactName(entry.get("name"))
          || !canonicalUuid(entry.get("revision"))
          || (previous != null && previous.compareTo((String) entry.get("name")) >= 0))
        throw new IOException("Ogiltig artefaktlista");
      previous = (String) entry.get("name");
      result.add(new ArtifactSummary(previous, (String) entry.get("revision")));
    }
    Object cursor = response.get("next_cursor");
    if (cursor != null && (list.size() != ARTIFACT_PAGE_SIZE || !cursor.equals(previous)))
      throw new IOException("Ogiltig artefaktlista");
    return new ArtifactListPage(List.copyOf(result), (String) cursor, false);
  }

  private ArtifactListPage legacyArtifacts(AgentTarget target, String projectId)
      throws IOException, InterruptedException {
    Map<?, ?> response;
    try {
      response = artifactRequest(target, "/v1/projects/" + projectId + "/artifacts");
    } catch (ArtifactResponseTooLargeException | InvalidArtifactResponseException ex) {
      throw new LegacyArtifactListException();
    }
    if (!(response.get("artifacts") instanceof List<?> list) || list.size() > MAX_LEGACY_ARTIFACTS)
      throw new LegacyArtifactListException();
    var result = new ArrayList<ArtifactSummary>();
    var names = new HashSet<String>();
    for (Object item : list) {
      if (!(item instanceof Map<?, ?> entry) || !artifactName(entry.get("name"))
          || !canonicalUuid(entry.get("revision")) || !names.add((String) entry.get("name")))
        throw new LegacyArtifactListException();
      result.add(new ArtifactSummary((String) entry.get("name"), (String) entry.get("revision")));
    }
    return new ArtifactListPage(List.copyOf(result), null, true);
  }

  private static String artifactPath(String projectId, String name) {
    if (!canonicalUuid(projectId) || !artifactName(name)) throw new IllegalArgumentException("Ogiltig artefakt");
    return "/v1/projects/" + projectId + "/artifacts/" + name;
  }

  ArtifactPage artifactHistory(AgentTarget target, String projectId, String name, String before)
      throws IOException, InterruptedException {
    if (before != null && !canonicalUuid(before)) throw new IllegalArgumentException("Ogiltig sidmarkör");
    Map<?, ?> response = artifactRequest(target, artifactPath(projectId, name) + "/revisions?limit="
        + HISTORY_PAGE_SIZE + (before == null ? "" : "&before=" + before));
    if (!(response.get("revisions") instanceof List<?> list) || list.isEmpty()
        || list.size() > HISTORY_PAGE_SIZE || !response.containsKey("next_cursor"))
      throw new IOException("Ogiltig revisionshistorik");
    var revisions = new ArrayList<String>();
    var seen = new HashSet<String>();
    for (Object item : list) {
      if (!canonicalUuid(item) || !seen.add((String) item) || item.equals(before))
        throw new IOException("Ogiltig revisionshistorik");
      revisions.add((String) item);
    }
    Object cursor = response.get("next_cursor");
    if (cursor != null && (!canonicalUuid(cursor) || list.size() != HISTORY_PAGE_SIZE
        || !cursor.equals(revisions.get(revisions.size() - 1))))
      throw new IOException("Ogiltig revisionshistorik");
    return new ArtifactPage(List.copyOf(revisions), (String) cursor);
  }

  Artifact artifactRevision(AgentTarget target, String projectId, String name, String revision)
      throws IOException, InterruptedException {
    if (!canonicalUuid(revision)) throw new IllegalArgumentException("Ogiltig revision");
    Map<?, ?> response = artifactRequest(target, artifactPath(projectId, name) + "/revisions/" + revision);
    if (!(response.get("version") instanceof Integer version) || version != 1
        || !projectId.equals(response.get("project_id")) || !name.equals(response.get("name"))
        || !revision.equals(response.get("revision")) || !(response.get("text") instanceof String text)
        || !StandardCharsets.UTF_8.newEncoder().canEncode(text)
        || text.getBytes(StandardCharsets.UTF_8).length > 4096)
      throw new IOException("Ogiltig artefaktrevision");
    return new Artifact(projectId, name, revision, text);
  }

  SourcePage sources(AgentTarget target, String projectId, String after)
      throws IOException, InterruptedException {
    if (!canonicalUuid(projectId) || (after != null && !canonicalUuid(after)))
      throw new IllegalArgumentException("Ogiltigt projekt eller sidmarkör");
    Map<?, ?> response = sourceRequest(target, "/v1/projects/" + projectId + "/sources?limit="
        + SOURCE_PAGE_SIZE + (after == null ? "" : "&after=" + after), MAX_SOURCE_PAGE_RESPONSE);
    if (response.size() != 2 || !(response.get("sources") instanceof List<?> list)
        || list.size() > SOURCE_PAGE_SIZE || !response.containsKey("next_cursor"))
      throw new IOException("Ogiltig källista");
    List<SourceSummary> result = new ArrayList<>();
    String previous = after;
    for (Object item : list) {
      if (!canonicalUuid(item) || (previous != null && previous.compareTo((String) item) >= 0))
        throw new IOException("Ogiltig källista");
      previous = (String) item;
      result.add(new SourceSummary(previous));
    }
    Object cursor = response.get("next_cursor");
    if (cursor != null && (!canonicalUuid(cursor) || list.size() != SOURCE_PAGE_SIZE
        || !cursor.equals(previous)))
      throw new IOException("Ogiltig källista");
    return new SourcePage(List.copyOf(result), (String) cursor);
  }

  Source source(AgentTarget target, String projectId, String sourceId)
      throws IOException, InterruptedException {
    if (!canonicalUuid(projectId) || !canonicalUuid(sourceId))
      throw new IllegalArgumentException("Ogiltigt projekt eller käll-ID");
    Map<?, ?> response = sourceRequest(target,
        "/v1/projects/" + projectId + "/sources/" + sourceId, MAX_SOURCE_RESPONSE);
    return parseSource(response, projectId, sourceId);
  }

  private Source parseSource(Map<?, ?> response, String projectId, String sourceId) throws IOException {
    if (response.size() != 5 || !(response.get("version") instanceof Integer version) || version != 1
        || !projectId.equals(response.get("project_id")) || !sourceId.equals(response.get("source_id"))
        || !(response.get("sha256") instanceof String sha256) || !sha256.matches("[0-9a-f]{64}")
        || !(response.get("text") instanceof String text)
        || !StandardCharsets.UTF_8.newEncoder().canEncode(text))
      throw new IOException("Ogiltig källpost");
    byte[] utf8 = text.getBytes(StandardCharsets.UTF_8);
    if (utf8.length > MAX_SOURCE_BYTES) throw new IOException("Källan överskrider storleksgränsen");
    try {
      byte[] expected = HexFormat.of().parseHex(sha256);
      byte[] actual = MessageDigest.getInstance("SHA-256").digest(utf8);
      if (!MessageDigest.isEqual(expected, actual)) throw new IOException("Ogiltig källpost");
    } catch (NoSuchAlgorithmException | IllegalArgumentException ex) {
      throw new IOException("Ogiltig källpost");
    }
    return new Source(projectId, sourceId, sha256, text);
  }

  Source putSource(SourceImportAttempt attempt, BooleanSupplier currentContext)
      throws IOException, InterruptedException {
    if (attempt == null || currentContext == null
        || !canonicalUuid(attempt.projectId()) || !canonicalUuid(attempt.sourceId())
        || !StandardCharsets.UTF_8.newEncoder().canEncode(attempt.text()))
      throw new IllegalArgumentException("Ogiltigt källimportförsök");
    byte[] utf8 = attempt.text().getBytes(StandardCharsets.UTF_8);
    if (utf8.length > MAX_SOURCE_BYTES) throw new IllegalArgumentException("Källfilen är större än 1 MiB.");
    if (!attempt.target().isCurrent() || !currentContext.getAsBoolean())
      throw new SourceImportPreflightException();
    HttpRequest request = HttpRequest.newBuilder(URI.create(attempt.target().baseUrl()
        + "/v1/projects/" + attempt.projectId() + "/sources/" + attempt.sourceId()))
        .timeout(artifactTimeout)
        .header("Authorization", "Bearer " + attempt.target().token())
        .header("Cache-Control", "no-store")
        .header("Content-Type", "text/plain; charset=utf-8")
        .PUT(HttpRequest.BodyPublishers.ofByteArray(utf8)).build();
    if (!attempt.target().isCurrent() || !currentContext.getAsBoolean())
      throw new SourceImportPreflightException();
    HttpResponse<byte[]> response;
    try {
      response = http.send(request, info -> info.statusCode() == 200
          ? new LimitedBody(MAX_SOURCE_RESPONSE, new SourceResponseTooLargeException())
          : new StatusOnlyBody());
    } catch (IOException ex) {
      for (Throwable cause = ex; cause != null; cause = cause.getCause()) {
        if (cause instanceof SourceResponseTooLargeException) throw new SourceResponseTooLargeException();
      }
      if (ex instanceof HttpTimeoutException) throw new HttpTimeoutException("Agentens tidsgräns överskreds");
      throw new ArtifactTransportException();
    }
    if (response.statusCode() != 200) throw new ApiException(response.statusCode());
    final Map<?, ?> body;
    try {
      String json = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(response.body())).toString();
      Object value = JSON.readValue(json, Object.class);
      if (value instanceof Map<?, ?> map) body = map;
      else throw new IOException("Ogiltigt källsvar");
    } catch (IOException ignored) {
      throw new IOException("Ogiltigt källsvar");
    }
    Source source = parseSource(body, attempt.projectId(), attempt.sourceId());
    if (!attempt.text().equals(source.text())) throw new IOException("Ogiltigt källsvar");
    return source;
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
    return chat(message, sessionId, repositoryId, repositoryName, null);
  }

  public ChatResult chat(String message, String sessionId, String repositoryId, String repositoryName,
      String expectedProvider) throws IOException, InterruptedException {
    return chatRequest(message, sessionId, repositoryId, repositoryName, AgentTarget.current(), null, null, null,
        expectedProvider);
  }

  ChatResult chatWithSource(String message, String sessionId, String repositoryId, String repositoryName,
      AgentTarget target, String projectId, String sourceId, BooleanSupplier currentContext,
      String expectedProvider)
      throws IOException, InterruptedException {
    if (target == null || sessionId == null || sessionId.isBlank()
        || !canonicalUuid(projectId) || !canonicalUuid(sourceId) || currentContext == null)
      throw new IllegalArgumentException("Ogiltigt källval");
    if (!currentContext.getAsBoolean() || !target.isCurrent())
      throw new PreflightException("Kontexten har ändrats; inget meddelande skickades.");
    Map<?, ?> capabilities;
    try {
      capabilities = artifactRequest(target, "/v1/capabilities");
    } catch (IOException ex) {
      throw new PreflightException("Agentens stöd för meddelanden med källa kunde inte verifieras; inget meddelande skickades.");
    }
    if (!Integer.valueOf(1).equals(capabilities.get("version"))
        || !Boolean.TRUE.equals(capabilities.get("selectedProjectSourceChat")))
      throw new PreflightException("Agenten stöder inte meddelanden med källa; inget meddelande skickades.");
    if (!projectId.equals(artifactProject(target, sessionId)))
      throw new PreflightException("Projektkopplingen har ändrats; inget meddelande skickades.");
    return chatRequest(message, sessionId, repositoryId, repositoryName, target,
        projectId, sourceId, () -> currentContext.getAsBoolean() && target.isCurrent(), expectedProvider);
  }

  /** How the user answered a question about a change. */
  enum Decision { APPROVE, APPROVE_SESSION, DENY }

  /** A change the agent will only make if it is approved. */
  record ApprovalRequest(String id, String tool, boolean destructive, boolean sessionApprovable,
      int expiresInSeconds, String arguments) {}

  /** Answers a question about a change. It is called on the thread that waits for the reply. */
  interface Approver { Decision decide(ApprovalRequest request); }

  private record Post(int status, Map<?, ?> body) {}

  /**
   * How long the plugin waits for an answer. A turn can take many minutes, as the agent calls the model
   * and the tools several times; it is as long as the agent's own limit for one model call (15 minutes)
   * plus time for the steps after it.
   */
  static final Duration CHAT_TIMEOUT = Duration.ofMinutes(30);

  private Post post(AgentTarget target, String path, String body) throws IOException, InterruptedException {
    HttpRequest request = HttpRequest.newBuilder(URI.create(target.baseUrl() + path))
        .timeout(CHAT_TIMEOUT)
        .header("Authorization", "Bearer " + target.token())
        .header("Content-Type", "application/json")
        .POST(HttpRequest.BodyPublishers.ofString(body)).build();
    HttpResponse<String> response = http.send(request, HttpResponse.BodyHandlers.ofString());
    Map<?, ?> map = Map.of();
    try {
      if (JSON.readValue(Objects.requireNonNullElse(response.body(), ""), Object.class) instanceof Map<?, ?> parsed)
        map = parsed;
    } catch (IOException ignored) {
      // The response body is untrusted and must not be included in errors.
    }
    return new Post(response.statusCode(), map);
  }

  /**
   * Sends a message in an existing session. A change that needs approval comes back as a question,
   * which the approver answers before the reply is fetched.
   */
  ChatResult chatInteractive(String message, String sessionId, String repositoryId, String repositoryName,
      String expectedProvider, Approver approver) throws IOException, InterruptedException {
    return chatInteractive(message, sessionId, repositoryId, repositoryName, null, null, expectedProvider, approver);
  }

  ChatResult chatInteractive(String message, String sessionId, String repositoryId, String repositoryName,
      String modelId, String modelTitle, String expectedProvider, Approver approver)
      throws IOException, InterruptedException {
    return chatInteractive(message, sessionId, repositoryId, repositoryName, modelId, modelTitle, List.of(),
        expectedProvider, approver);
  }

  /** The symbols that the user picked with "@", as the agent wants them. */
  static String mentionsJson(List<MentionPopup.Mention> mentions) {
    if (mentions == null || mentions.isEmpty()) return "";
    StringBuilder json = new StringBuilder(",\"mentions\":[");
    boolean first = true;
    for (MentionPopup.Mention mention : mentions) {
      if (!canonicalUuid(mention.uuid())) continue;
      json.append(first ? "" : ",").append("{\"symbolId\":").append(jsonString(mention.uuid()))
          .append(",\"title\":").append(jsonString(mention.title()))
          .append(",\"objectType\":").append(jsonString(mention.type())).append("}");
      first = false;
    }
    return first ? "" : json.append("]").toString();
  }

  /** As above, with the model that is open in the active tab, if there is one. */
  ChatResult chatInteractive(String message, String sessionId, String repositoryId, String repositoryName,
      String modelId, String modelTitle, List<MentionPopup.Mention> mentions, String expectedProvider,
      Approver approver) throws IOException, InterruptedException {
    if (sessionId == null || sessionId.isBlank()) throw new IllegalArgumentException("Ogiltig session");
    AgentTarget target = AgentTarget.current();
    String body = "{\"sessionId\":" + jsonString(sessionId)
        + (expectedProvider != null ? ",\"expectedProvider\":" + jsonString(expectedProvider) : "")
        + ",\"message\":" + jsonString(message)
        + ",\"context\":{\"repositoryId\":" + jsonString(repositoryId)
        + (repositoryName != null && !repositoryName.isBlank()
            ? ",\"repositoryName\":" + jsonString(repositoryName) : "")
        + (canonicalUuid(modelId) ? ",\"modelId\":" + jsonString(modelId) : "")
        + (canonicalUuid(modelId) && modelTitle != null && !modelTitle.isBlank()
            ? ",\"modelTitle\":" + jsonString(modelTitle) : "")
        + mentionsJson(mentions)
        + "},\"interactiveApproval\":true}";
    Post result = post(target, "/v1/chat", body);
    for (int round = 0; round < 64; round++) {
      if (result.status() != 200 || !(result.body().get("approval") instanceof Map<?, ?> approval)) break;
      if (!(approval.get("id") instanceof String id) || id.isBlank() || !(approval.get("tool") instanceof String tool))
        throw new IOException("Ogiltigt godkännandesvar");
      int expires = approval.get("expiresInSeconds") instanceof Number number ? number.intValue() : 600;
      ApprovalRequest request = new ApprovalRequest(id, tool, Boolean.TRUE.equals(approval.get("destructive")),
          Boolean.TRUE.equals(approval.get("sessionApprovable")), Math.max(1, Math.min(expires, 3600)),
          JSON.writerWithDefaultPrettyPrinter().writeValueAsString(approval.get("arguments")));
      Decision decision;
      try { decision = approver.decide(request); }
      catch (RuntimeException ex) { decision = Decision.DENY; }
      result = post(target, "/v1/approvals/" + java.net.URLEncoder.encode(id, StandardCharsets.UTF_8),
          "{\"sessionId\":" + jsonString(sessionId) + ",\"approve\":" + (decision != Decision.DENY)
              + (decision == Decision.APPROVE_SESSION ? ",\"forSession\":true" : "") + "}");
    }
    Map<?, ?> map = result.body();
    List<String> tools = new ArrayList<>();
    if (map.get("toolsUsed") instanceof List<?> used)
      for (Object item : used) if (item instanceof String name) tools.add(name);
    String error = map.get("error") instanceof String text ? text : null;
    if (result.status() == 200 && map.get("approval") != null) error = "För många godkännanden i ett svar";
    return new ChatResult(result.status(),
        map.get("sessionId") instanceof String id ? id : sessionId,
        map.get("reply") instanceof String reply ? reply : "", List.copyOf(tools), error);
  }

  /** A change made in 2c8 through the agent, from any chat. Only the models it names, and the one it created, are of interest here. */
  public record Change(long seq, String repositoryId, String tool, List<String> modelIds, String createdModelId) {}

  public record ChangeBatch(long latest, List<Change> changes) {}

  /**
   * The changes after {@code since}, waiting up to {@code waitSeconds} for one if there is none. Without
   * {@code since} the answer comes at once, with no changes, and {@code latest} tells where to start.
   */
  ChangeBatch changes(AgentTarget target, Long since, int waitSeconds) throws IOException, InterruptedException {
    String path = "/v1/changes" + (since == null ? "" : "?since=" + since + "&wait=" + waitSeconds);
    Map<?, ?> response = modelRequest(target, path, null);
    // Without it the answer is not the change feed, and asking again at once would never stop.
    if (!(response.get("latest") instanceof Number number))
      throw new IOException("the agent's answer is not a list of changes");
    long latest = number.longValue();
    List<Change> found = new ArrayList<>();
    if (response.get("changes") instanceof List<?> list) {
      for (Object item : list) {
        if (!(item instanceof Map<?, ?> change)) continue;
        List<String> models = new ArrayList<>();
        if (change.get("targets") instanceof Map<?, ?> targets) {
          for (String key : new String[] {"modelId", "modelIds"})
            if (targets.get(key) instanceof List<?> ids)
              for (Object id : ids) if (id instanceof String text && !models.contains(text)) models.add(text);
        }
        found.add(new Change(change.get("seq") instanceof Number n ? n.longValue() : 0,
            change.get("repositoryId") instanceof String repo ? repo : "",
            change.get("tool") instanceof String tool ? tool : "", List.copyOf(models),
            change.get("createdModelId") instanceof String created && !created.isBlank() ? created : null));
      }
    }
    return new ChangeBatch(latest, List.copyOf(found));
  }

  /** Ends the approval of all changes in the session, so that the agent asks again. */
  void revokeSessionApproval(String sessionId) throws IOException, InterruptedException {
    Post result = post(AgentTarget.current(), "/v1/session/approval/revoke",
        "{\"sessionId\":" + jsonString(sessionId) + "}");
    if (result.status() < 200 || result.status() >= 300) throw new ApiException(result.status());
  }

  private ChatResult chatRequest(String message, String sessionId, String repositoryId, String repositoryName,
      AgentTarget target, String projectId, String sourceId, BooleanSupplier currentContext,
      String expectedProvider)
      throws IOException, InterruptedException {
    String body =
        "{"
            + (sessionId != null && !sessionId.isBlank()
                ? "\"sessionId\":" + jsonString(sessionId) + ","
                : "")
            + (expectedProvider != null ? "\"expectedProvider\":" + jsonString(expectedProvider) + "," : "")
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
            + (sourceId == null ? "" : ",\"projectSource\":{\"projectId\":"
                + jsonString(projectId) + ",\"sourceId\":" + jsonString(sourceId) + "}")
            + "}";

    HttpRequest req =
        HttpRequest.newBuilder(URI.create(target.baseUrl() + "/v1/chat"))
            .timeout(CHAT_TIMEOUT)
            .header("Authorization", "Bearer " + target.token())
            .header("Content-Type", "application/json")
            .POST(HttpRequest.BodyPublishers.ofString(body))
            .build();

    if (currentContext != null && !currentContext.getAsBoolean())
      throw new PreflightException("Kontexten har ändrats; inget meddelande skickades.");
    if (sourceId != null) {
      HttpResponse<byte[]> response = http.send(req, info -> info.statusCode() == 200
          ? new LimitedBody(MAX_ARTIFACT_RESPONSE, new ArtifactResponseTooLargeException())
          : new StatusOnlyBody());
      if (response.statusCode() != 200)
        return new ChatResult(response.statusCode(), "", "", List.of(), "Meddelandet med källa avvisades");
      try {
        String text = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(response.body())).toString();
        Object parsed = JSON.readValue(text, Object.class);
        if (parsed instanceof Map<?, ?> map && sessionId.equals(map.get("sessionId"))
            && map.get("reply") instanceof String reply && !reply.isBlank()
            && map.containsKey("error") && map.get("error") == null
            && map.get("toolsUsed") instanceof List<?> tools && tools.isEmpty())
          return new ChatResult(200, sessionId, reply, List.of(), null);
      } catch (IOException ignored) {
        // Do not expose untrusted response bodies.
      }
      throw new IOException("Ogiltigt svar på meddelandet med källa");
    }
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
