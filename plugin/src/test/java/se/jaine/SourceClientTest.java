package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.List;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

final class SourceClientTest {
  private static final String PROJECT = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String TOKEN = "synthetic-source-token";

  private static String uuid(int value) {
    return String.format("00000000-0000-4000-8000-%012d", value);
  }

  private static String digest(String text) throws Exception {
    return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256")
        .digest(text.getBytes(StandardCharsets.UTF_8)));
  }

  private static void restore(String key, String old) {
    if (old == null) System.clearProperty(key); else System.setProperty(key, old);
  }

  @Test void sourcePagesAreAuthenticatedValidatedAndPaginated() throws Exception {
    AtomicReference<byte[]> body = new AtomicReference<>("{}".getBytes(StandardCharsets.UTF_8));
    AtomicReference<String> uri = new AtomicReference<>();
    AtomicInteger status = new AtomicInteger(200), requests = new AtomicInteger();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/", e -> {
      try {
        requests.incrementAndGet();
        assertEquals("GET", e.getRequestMethod());
        assertEquals("Bearer " + TOKEN, e.getRequestHeaders().getFirst("Authorization"));
        assertEquals("no-store", e.getRequestHeaders().getFirst("Cache-Control"));
        uri.set(e.getRequestURI().toString());
        byte[] bytes = body.get();
        e.sendResponseHeaders(status.get(), bytes.length);
        e.getResponseBody().write(bytes);
        e.close();
      } catch (IOException ignored) { e.close(); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    try {
      AgentClient client = new AgentClient();
      AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
      List<String> first = new ArrayList<>();
      for (int i = 0; i < 100; i++) first.add("\"" + uuid(i) + "\"");
      body.set(("{\"sources\":[" + String.join(",", first) + "],\"next_cursor\":\"" + uuid(99) + "\"}")
          .getBytes(StandardCharsets.UTF_8));
      AgentClient.SourcePage page = client.sources(target, PROJECT, null);
      assertEquals(100, page.sources().size());
      assertEquals(uuid(99), page.nextCursor());
      assertEquals("/v1/projects/" + PROJECT + "/sources?limit=100", uri.get());

      body.set(("{\"sources\":[\"" + uuid(100) + "\"],\"next_cursor\":null}")
          .getBytes(StandardCharsets.UTF_8));
      page = client.sources(target, PROJECT, uuid(99));
      assertEquals(uuid(100), page.sources().get(0).sourceId());
      assertTrue(uri.get().endsWith("?limit=100&after=" + uuid(99)));

      for (String invalid : List.of(
          "{\"sources\":[]}",
          "{\"sources\":[],\"next_cursor\":\"" + uuid(1) + "\"}",
          "{\"sources\":[\"" + uuid(1) + "\",\"" + uuid(1) + "\"],\"next_cursor\":null}",
          "{\"sources\":[\"" + uuid(2) + "\",\"" + uuid(1) + "\"],\"next_cursor\":null}",
          "{\"sources\":[\"NOT-A-UUID\"],\"next_cursor\":null}",
          "{\"sources\":[],\"next_cursor\":null,\"secret\":\"" + TOKEN + "\"}",
          "{\"sources\":[],\"sources\":[],\"next_cursor\":null}",
          "{\"sources\":[],\"next_cursor\":null} {}")) {
        body.set(invalid.getBytes(StandardCharsets.UTF_8));
        IOException error = assertThrows(IOException.class, () -> client.sources(target, PROJECT, null));
        assertFalse(error.toString().contains(TOKEN));
      }
      List<String> tooMany = new ArrayList<>();
      for (int i = 0; i < 101; i++) tooMany.add("\"" + uuid(i) + "\"");
      body.set(("{\"sources\":[" + String.join(",", tooMany) + "],\"next_cursor\":null}")
          .getBytes(StandardCharsets.UTF_8));
      assertThrows(IOException.class, () -> client.sources(target, PROJECT, null));
      body.set(("{\"sources\":[],\"next_cursor\":null,\"padding\":\"" + "x".repeat(16 * 1024) + "\"}")
          .getBytes(StandardCharsets.UTF_8));
      assertThrows(AgentClient.SourceResponseTooLargeException.class,
          () -> client.sources(target, PROJECT, null));
      int count = requests.get();
      for (String invalidId : List.of("../bad", PROJECT.toUpperCase())) {
        assertThrows(IllegalArgumentException.class, () -> client.sources(target, invalidId, null));
      }
      assertThrows(IllegalArgumentException.class, () -> client.sources(target, PROJECT, "not-a-uuid"));
      assertEquals(count, requests.get());

      status.set(404);
      AgentClient.ApiException missing = assertThrows(AgentClient.ApiException.class,
          () -> client.sources(target, PROJECT, null));
      assertEquals(404, missing.status());
      assertFalse(missing.toString().contains(TOKEN));
      assertEquals(count + 1, requests.get());
      status.set(503);
      body.set(TOKEN.getBytes(StandardCharsets.UTF_8));
      AgentClient.ApiException unavailable = assertThrows(AgentClient.ApiException.class,
          () -> client.sources(target, PROJECT, null));
      assertEquals(503, unavailable.status());
      assertFalse(unavailable.toString().contains(TOKEN));
      System.setProperty("jaine.agent.token", "changed");
      count = requests.get();
      assertThrows(IOException.class, () -> client.sources(target, PROJECT, null));
      assertEquals(count, requests.get());
    } finally {
      server.stop(0);
      restore("jaine.agent.baseUrl", url);
      restore("jaine.agent.token", token);
    }
  }

  @Test void readsValidateIdentityDigestAndUtf8AndAcceptOneMiBAfterJsonEscaping() throws Exception {
    AtomicReference<byte[]> body = new AtomicReference<>("{}".getBytes(StandardCharsets.UTF_8));
    AtomicReference<String> uri = new AtomicReference<>();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/", e -> {
      try {
        assertEquals("GET", e.getRequestMethod());
        assertEquals("Bearer " + TOKEN, e.getRequestHeaders().getFirst("Authorization"));
        assertEquals("no-store", e.getRequestHeaders().getFirst("Cache-Control"));
        uri.set(e.getRequestURI().toString());
        byte[] bytes = body.get();
        e.sendResponseHeaders(200, bytes.length);
        e.getResponseBody().write(bytes);
        e.close();
      } catch (IOException ignored) { e.close(); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    try {
      AgentClient client = new AgentClient();
      AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
      String sourceId = uuid(1);
      String controls = "\0".repeat(1024 * 1024);
      String escaped = "\\u0000".repeat(1024 * 1024);
      body.set(("{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"source_id\":\"" + sourceId
          + "\",\"sha256\":\"" + digest(controls) + "\",\"text\":\"" + escaped + "\"}")
          .getBytes(StandardCharsets.UTF_8));
      AgentClient.Source source = client.source(target, PROJECT, sourceId);
      assertEquals(1024 * 1024, source.text().getBytes(StandardCharsets.UTF_8).length);
      assertEquals(controls, source.text());
      assertTrue(uri.get().endsWith("/v1/projects/" + PROJECT + "/sources/" + sourceId));

      String validText = "Å\nsource";
      String valid = "{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"source_id\":\"" + sourceId
          + "\",\"sha256\":\"" + digest(validText) + "\",\"text\":\"Å\\nsource\"}";
      for (String invalid : List.of(
          valid.replace("\"version\":1", "\"version\":2"),
          valid.replace(PROJECT, uuid(2)),
          valid.replace(sourceId, uuid(2)),
          valid.replace(digest(validText), "0".repeat(64)),
          valid.replace("\"Å\\nsource\"", "\"Å\\nsource\",\"extra\":\"x\""),
          valid.replace("Å\\nsource", "\\" + "ud800"),
          valid + " {}")) {
        body.set(invalid.getBytes(StandardCharsets.UTF_8));
        IOException error = assertThrows(IOException.class, () -> client.source(target, PROJECT, sourceId));
        assertFalse(error.toString().contains(TOKEN));
        assertFalse(error.toString().contains(invalid));
      }
      String prefix = "{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"source_id\":\"" + sourceId
          + "\",\"sha256\":\"" + digest(validText) + "\",\"text\":\"";
      ByteArrayOutputStream malformedUtf8 = new ByteArrayOutputStream();
      malformedUtf8.write(prefix.getBytes(StandardCharsets.US_ASCII));
      malformedUtf8.write(0xc3);
      malformedUtf8.write(0x28);
      malformedUtf8.write("\"}".getBytes(StandardCharsets.US_ASCII));
      body.set(malformedUtf8.toByteArray());
      assertThrows(IOException.class, () -> client.source(target, PROJECT, sourceId));

      String overLimit = "x".repeat(1024 * 1024 + 1);
      body.set(("{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"source_id\":\"" + sourceId
          + "\",\"sha256\":\"" + digest(overLimit) + "\",\"text\":\"" + overLimit + "\"}")
          .getBytes(StandardCharsets.UTF_8));
      assertThrows(IOException.class, () -> client.source(target, PROJECT, sourceId));

      byte[] oversized = ("{\"padding\":\"" + "x".repeat(6 * 1024 * 1024 + 1025) + "\"}")
          .getBytes(StandardCharsets.UTF_8);
      body.set(oversized);
      assertThrows(AgentClient.SourceResponseTooLargeException.class,
          () -> client.source(target, PROJECT, sourceId));
      assertThrows(IllegalArgumentException.class, () -> client.source(target, "../bad", sourceId));
      assertThrows(IllegalArgumentException.class, () -> client.source(target, PROJECT, "not-a-uuid"));
    } finally {
      server.stop(0);
      restore("jaine.agent.baseUrl", url);
      restore("jaine.agent.token", token);
    }
  }
}
