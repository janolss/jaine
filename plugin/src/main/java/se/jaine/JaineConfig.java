package se.jaine;

import com.fasterxml.jackson.databind.ObjectMapper;
import java.io.IOException;
import java.io.InputStream;
import java.net.URI;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.attribute.PosixFilePermission;
import java.util.Map;
import java.util.Properties;

/** Plugin config: system properties override classpath jaine.properties. */
public final class JaineConfig {

  private static final Properties PROPS = load();
  private static volatile AgentConnection runtimeConnection;

  record AgentConnection(String baseUrl, String token) {
    @Override public String toString() { return "AgentConnection[redacted]"; }
  }

  private JaineConfig() {}

  private static Properties load() {
    Properties p = new Properties();
    try (InputStream in = JaineConfig.class.getResourceAsStream("/jaine.properties")) {
      if (in != null) {
        p.load(in);
      }
    } catch (IOException ignored) {
      // defaults below
    }
    return p;
  }

  private static String get(String key, String fallback) {
    String sys = System.getProperty(key);
    if (sys != null && !sys.isBlank()) {
      return sys.trim();
    }
    String fromFile = PROPS.getProperty(key);
    if (fromFile != null && !fromFile.isBlank()) {
      return fromFile.trim();
    }
    return fallback;
  }

  public static String agentBaseUrl() {
    return connection().baseUrl();
  }

  public static String agentToken() {
    return connection().token();
  }

  /**
   * The connection in use: one entered by hand, then one set by system properties, then the web agent
   * that announces itself in the user's data directory, and last the packaged defaults.
   */
  static AgentConnection connection() {
    AgentConnection configured = runtimeConnection;
    if (configured != null) return configured;
    if (System.getProperty("jaine.agent.baseUrl") == null && System.getProperty("jaine.agent.token") == null) {
      AgentConnection announced = announcedAgent();
      if (announced != null) return announced;
    }
    return new AgentConnection(
        get("jaine.agent.baseUrl", "http://127.0.0.1:8787").replaceAll("/$", ""),
        get("jaine.agent.token", "dev-change-me"));
  }

  private static final ObjectMapper JSON = new ObjectMapper();

  /** Where the web agent writes its address and token; the property is for tests. */
  static Path agentFile() {
    String set = System.getProperty("jaine.agent.file");
    if (set != null && !set.isBlank()) return Path.of(set);
    String home = System.getProperty("user.home", "");
    String os = System.getProperty("os.name", "").toLowerCase(java.util.Locale.ROOT);
    Path data;
    if (os.contains("mac")) data = Path.of(home, "Library", "Application Support", "JAIne", "Data");
    else if (os.contains("win")) {
      String local = System.getenv("LOCALAPPDATA");
      data = Path.of(local != null && !local.isBlank() ? local : home + "\\AppData\\Local", "JAIne");
    } else {
      String xdg = System.getenv("XDG_DATA_HOME");
      // A relative value is ignored, as the agent does.
      data = xdg != null && !xdg.isBlank() && Path.of(xdg).isAbsolute() ? Path.of(xdg, "jaine") : Path.of(home, ".local", "share", "jaine");
    }
    return data.resolve("agent.json");
  }

  /**
   * The running web agent, if its file is private, well formed, safe to use and from a process that
   * is still alive. The port and token change at every start, so this is read at every use.
   */
  static AgentConnection announcedAgent() {
    try {
      Path file = agentFile();
      if (!Files.isRegularFile(file, java.nio.file.LinkOption.NOFOLLOW_LINKS) || Files.size(file) > 4096) return null;
      try {
        var permissions = Files.getPosixFilePermissions(file, java.nio.file.LinkOption.NOFOLLOW_LINKS);
        if (permissions.stream().anyMatch(p -> p != PosixFilePermission.OWNER_READ
            && p != PosixFilePermission.OWNER_WRITE)) return null;
      } catch (UnsupportedOperationException ignored) {
        // No POSIX permissions here; the file is then in the user's own directory.
      }
      Object value = JSON.readValue(Files.readAllBytes(file), Object.class);
      if (!(value instanceof Map<?, ?> map) || !(map.get("baseUrl") instanceof String baseUrl)
          || !(map.get("token") instanceof String token)) return null;
      if (map.get("pid") instanceof Number pid && ProcessHandle.of(pid.longValue()).isEmpty()) return null;
      return validated(baseUrl, token);
    } catch (IOException | RuntimeException ex) {
      return null;
    }
  }

  static void connect(String baseUrl, String token) {
    runtimeConnection = validated(baseUrl, token);
  }

  private static AgentConnection validated(String baseUrl, String token) {
    if (baseUrl == null || token == null || token.isEmpty() || token.length() > 4096
        || !token.chars().allMatch(ch -> ch >= 0x21 && ch <= 0x7e))
      throw new IllegalArgumentException("Ange agentadress och token.");
    URI uri;
    try { uri = URI.create(baseUrl.trim()); }
    catch (IllegalArgumentException ex) { throw new IllegalArgumentException("Ogiltig agentadress."); }
    if (uri.getHost() == null || uri.getRawUserInfo() != null || uri.getRawQuery() != null
        || uri.getRawFragment() != null || (!"https".equalsIgnoreCase(uri.getScheme())
        && !("http".equalsIgnoreCase(uri.getScheme()) && "127.0.0.1".equals(uri.getHost()))))
      throw new IllegalArgumentException("Använd HTTPS eller http://127.0.0.1 för den lokala agenten.");
    return new AgentConnection(baseUrl.trim().replaceAll("/$", ""), token);
  }
}
