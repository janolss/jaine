package se.jaine;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;

import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;

final class PluginConfigTest {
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
