package se.jaine;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertFalse;

import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;

final class PluginConfigTest {
  @Test
  void runtimeConnectionIsPrivateAndRequiresSafeAddress() throws Exception {
    var field = JaineConfig.class.getDeclaredField("runtimeConnection");
    field.setAccessible(true);
    Object previous = field.get(null);
    try {
      JaineConfig.connect("http://127.0.0.1:1234/", "synthetic-token");
      assertEquals("http://127.0.0.1:1234", JaineConfig.connection().baseUrl());
      assertEquals("synthetic-token", JaineConfig.connection().token());
      assertFalse(JaineConfig.connection().toString().contains("synthetic-token"));
      assertThrows(IllegalArgumentException.class, () -> JaineConfig.connect("http://example.test", "token"));
      assertThrows(IllegalArgumentException.class, () -> JaineConfig.connect("https://user@example.test", "token"));
      assertThrows(IllegalArgumentException.class, () -> JaineConfig.connect("http://127.0.0.1", "bad token"));
      assertEquals("http://127.0.0.1:1234", JaineConfig.connection().baseUrl());
    } finally {
      field.set(null, previous);
    }
  }

  private static void restore(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }

  @Test
  void theWebAgentIsFoundThroughItsPrivateFileUnlessSomethingElseIsSet() throws Exception {
    var field = JaineConfig.class.getDeclaredField("runtimeConnection");
    field.setAccessible(true);
    Object previous = field.get(null);
    String oldFile = System.getProperty("jaine.agent.file");
    String oldUrl = System.getProperty("jaine.agent.baseUrl"), oldToken = System.getProperty("jaine.agent.token");
    java.nio.file.Path dir = java.nio.file.Files.createTempDirectory("jaine-agent-file");
    java.nio.file.Path file = dir.resolve("agent.json");
    String alive = "{\"baseUrl\":\"http://127.0.0.1:4321\",\"token\":\"found-token\",\"pid\":"
        + ProcessHandle.current().pid() + "}";
    try {
      field.set(null, null);
      System.clearProperty("jaine.agent.baseUrl");
      System.clearProperty("jaine.agent.token");
      System.setProperty("jaine.agent.file", file.toString());
      assertEquals("dev-change-me", JaineConfig.connection().token(), "no file: the packaged defaults");

      java.nio.file.Files.writeString(file, alive);
      java.nio.file.Files.setPosixFilePermissions(file, java.util.Set.of(
          java.nio.file.attribute.PosixFilePermission.OWNER_READ,
          java.nio.file.attribute.PosixFilePermission.OWNER_WRITE));
      assertEquals("http://127.0.0.1:4321", JaineConfig.connection().baseUrl());
      assertEquals("found-token", JaineConfig.connection().token());

      java.nio.file.Files.setPosixFilePermissions(file, java.util.Set.of(
          java.nio.file.attribute.PosixFilePermission.OWNER_READ,
          java.nio.file.attribute.PosixFilePermission.OWNER_WRITE,
          java.nio.file.attribute.PosixFilePermission.GROUP_READ));
      assertEquals("dev-change-me", JaineConfig.connection().token(), "a file others can read is not trusted");

      for (String bad : new String[] {
          alive.replace("http://127.0.0.1:4321", "http://example.test"),
          alive.replace("found-token", "bad token"),
          alive.replaceAll("\"pid\":\\d+", "\"pid\":999999999"),
          "not json"}) {
        java.nio.file.Files.writeString(file, bad);
        java.nio.file.Files.setPosixFilePermissions(file, java.util.Set.of(
            java.nio.file.attribute.PosixFilePermission.OWNER_READ,
            java.nio.file.attribute.PosixFilePermission.OWNER_WRITE));
        assertEquals("dev-change-me", JaineConfig.connection().token(), bad);
      }

      java.nio.file.Files.writeString(file, alive);
      java.nio.file.Files.setPosixFilePermissions(file, java.util.Set.of(
          java.nio.file.attribute.PosixFilePermission.OWNER_READ,
          java.nio.file.attribute.PosixFilePermission.OWNER_WRITE));
      System.setProperty("jaine.agent.token", "explicit");
      assertEquals("explicit", JaineConfig.connection().token(), "system properties win");
      System.clearProperty("jaine.agent.token");
      JaineConfig.connect("http://127.0.0.1:9999", "typed");
      assertEquals("typed", JaineConfig.connection().token(), "what the user typed wins");
    } finally {
      field.set(null, previous);
      restore("jaine.agent.file", oldFile);
      restore("jaine.agent.baseUrl", oldUrl);
      restore("jaine.agent.token", oldToken);
      java.nio.file.Files.deleteIfExists(file);
      java.nio.file.Files.deleteIfExists(dir);
    }
  }

  @Test
  void packagedConfigurationContainsOnlyPublicDefaults() throws Exception {
    try (InputStream config = JaineConfig.class.getResourceAsStream("/jaine.properties")) {
      assertNotNull(config);
      assertArrayEquals(("jaine.agent.baseUrl=http://127.0.0.1:8787\n"
          + "jaine.agent.token=dev-change-me\n").getBytes(StandardCharsets.UTF_8), config.readAllBytes(),
          "Konfigurera agenten vid körning, inte i den paketerade konfigurationen");
    }
  }
}
