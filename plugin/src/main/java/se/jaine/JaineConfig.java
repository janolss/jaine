package se.jaine;

import java.io.IOException;
import java.io.InputStream;
import java.net.URI;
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

  static AgentConnection connection() {
    AgentConnection configured = runtimeConnection;
    return configured != null ? configured : new AgentConnection(
        get("jaine.agent.baseUrl", "http://127.0.0.1:8787").replaceAll("/$", ""),
        get("jaine.agent.token", "dev-change-me"));
  }

  static void connect(String baseUrl, String token) {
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
    runtimeConnection = new AgentConnection(baseUrl.trim().replaceAll("/$", ""), token);
  }
}
