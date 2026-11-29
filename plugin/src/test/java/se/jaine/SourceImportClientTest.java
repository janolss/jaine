package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.io.IOException;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.HexFormat;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

final class SourceImportClientTest {
  private static final String PROJECT = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String TOKEN = "synthetic-import-token";
  private static final Path FIXTURES = Path.of("target", "source-import-fixtures");

  private static String digest(String text) throws Exception {
    return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256")
        .digest(text.getBytes(StandardCharsets.UTF_8)));
  }

  private static void restore(String key, String old) {
    if (old == null) System.clearProperty(key); else System.setProperty(key, old);
  }

  @AfterEach void cleanFixtures() throws IOException {
    if (Files.exists(FIXTURES)) {
      try (var files = Files.list(FIXTURES)) {
        for (Path path : files.toList()) Files.deleteIfExists(path);
      }
      Files.deleteIfExists(FIXTURES);
    }
  }

  @Test void boundedLocalReadAcceptsExactlyOneMiBAndRejectsLargeOrInvalidUtf8() throws Exception {
    Files.createDirectories(FIXTURES);
    String maxText = "å".repeat(1024 * 512);
    Path maxFile = FIXTURES.resolve("max.txt");
    Files.write(maxFile, maxText.getBytes(StandardCharsets.UTF_8));
    assertEquals(AgentClient.MAX_SOURCE_BYTES, Files.size(maxFile));
    assertEquals(maxText, AgentClient.readLocalSource(maxFile));

    Path tooLarge = FIXTURES.resolve("too-large.txt");
    Files.write(tooLarge, new byte[AgentClient.MAX_SOURCE_BYTES + 1]);
    AgentClient.SourceFileException oversized = assertThrows(AgentClient.SourceFileException.class,
        () -> AgentClient.readLocalSource(tooLarge));
    assertTrue(oversized.getMessage().contains("1 MiB"));
    assertFalse(oversized.toString().contains(tooLarge.toString()));

    Path invalid = FIXTURES.resolve("invalid.txt");
    Files.write(invalid, new byte[]{(byte) 0xc3, 0x28});
    AgentClient.SourceFileException utf8 = assertThrows(AgentClient.SourceFileException.class,
        () -> AgentClient.readLocalSource(invalid));
    assertEquals("Källfilen är inte giltig UTF-8.", utf8.getMessage());
    assertFalse(utf8.toString().contains(invalid.toString()));

    AgentClient.AgentTarget target = new AgentClient.AgentTarget("http://127.0.0.1:1", TOKEN);
    assertThrows(IllegalArgumentException.class,
        () -> AgentClient.SourceImportAttempt.create(target, PROJECT, "x".repeat(AgentClient.MAX_SOURCE_BYTES + 1)));
    assertThrows(IllegalArgumentException.class,
        () -> AgentClient.SourceImportAttempt.create(target, PROJECT, "\ud800"));
  }

  @Test void retryUsesSameUuidAndExactBytesAndErrorsNeverExposeResponseBodies() throws Exception {
    AtomicReference<byte[]> stored = new AtomicReference<>();
    AtomicReference<String> firstPath = new AtomicReference<>(), retryPath = new AtomicReference<>();
    AtomicInteger puts = new AtomicInteger(), mode = new AtomicInteger();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/", e -> {
      try {
        assertEquals("PUT", e.getRequestMethod());
        assertEquals("Bearer " + TOKEN, e.getRequestHeaders().getFirst("Authorization"));
        assertEquals("no-store", e.getRequestHeaders().getFirst("Cache-Control"));
        assertEquals("text/plain; charset=utf-8", e.getRequestHeaders().getFirst("Content-Type"));
        byte[] body = e.getRequestBody().readAllBytes();
        int call = puts.incrementAndGet();
        String path = e.getRequestURI().getPath();
        if (call == 1) {
          firstPath.set(path);
          stored.set(body);
          e.close();
          return;
        }
        retryPath.set(path);
        if (mode.get() != 0) {
          byte[] failure = ("{\"error\":\"" + TOKEN + "\"}").getBytes(StandardCharsets.UTF_8);
          e.sendResponseHeaders(mode.get(), failure.length);
          e.getResponseBody().write(failure);
          e.close();
          return;
        }
        assertArrayEquals(stored.get(), body);
        String text = new String(body, StandardCharsets.UTF_8);
        String json = "{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"source_id\":\""
            + path.substring(path.lastIndexOf('/') + 1) + "\",\"sha256\":\"" + digest(text)
            + "\",\"text\":\"Å\\nsource\"}";
        byte[] response = json.getBytes(StandardCharsets.UTF_8);
        e.sendResponseHeaders(200, response.length);
        e.getResponseBody().write(response);
        e.close();
      } catch (Exception ex) { e.close(); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    try {
      AgentClient client = new AgentClient();
      AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
      AgentClient.SourceImportAttempt attempt =
          AgentClient.SourceImportAttempt.create(target, PROJECT, "Å\nsource");
      String sourceId = attempt.sourceId();
      assertTrue(sourceId.matches("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"));
      assertEquals("SourceImportAttempt[redacted]", attempt.toString());
      assertThrows(AgentClient.SourceImportPreflightException.class,
          () -> client.putSource(attempt, () -> false));
      assertEquals(0, puts.get());

      assertThrows(AgentClient.ArtifactTransportException.class,
          () -> client.putSource(attempt, () -> true));
      assertEquals(1, puts.get());
      AgentClient.Source saved = client.putSource(attempt, () -> true);
      assertEquals(2, puts.get());
      assertEquals(firstPath.get(), retryPath.get());
      assertEquals("/v1/projects/" + PROJECT + "/sources/" + sourceId, retryPath.get());
      assertEquals("Å\nsource", saved.text());
      assertEquals(sourceId, saved.sourceId());
      assertArrayEquals("Å\nsource".getBytes(StandardCharsets.UTF_8), stored.get());

      mode.set(409);
      AgentClient.ApiException conflict = assertThrows(AgentClient.ApiException.class,
          () -> client.putSource(attempt, () -> true));
      assertEquals(409, conflict.status());
      assertFalse(conflict.toString().contains(TOKEN));
      mode.set(503);
      AgentClient.ApiException failure = assertThrows(AgentClient.ApiException.class,
          () -> client.putSource(attempt, () -> true));
      assertEquals(503, failure.status());
      assertFalse(failure.toString().contains(TOKEN));

      System.setProperty("jaine.agent.token", "changed");
      int previous = puts.get();
      assertThrows(AgentClient.SourceImportPreflightException.class,
          () -> client.putSource(attempt, () -> true));
      assertEquals(previous, puts.get());
    } finally {
      server.stop(0);
      restore("jaine.agent.baseUrl", url);
      restore("jaine.agent.token", token);
    }
  }
}
