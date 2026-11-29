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
