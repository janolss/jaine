package se.jaine;

import java.io.IOException;
import java.io.InputStream;
import java.util.Properties;

/** Plugin config: system properties override classpath jaine.properties. */
public final class JaineConfig {

  private static final Properties PROPS = load();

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
    return get("jaine.agent.baseUrl", "http://127.0.0.1:8787").replaceAll("/$", "");
  }

  public static String agentToken() {
    return get("jaine.agent.token", "dev-change-me");
  }

  public static String repositoryId() {
    return get("jaine.context.repositoryId", "");
  }

  public static String repositoryName() {
    return get("jaine.context.repositoryName", "");
  }
}
