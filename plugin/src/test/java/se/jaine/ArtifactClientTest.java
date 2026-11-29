package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.io.IOException;
import java.net.InetSocketAddress;
import java.net.http.HttpTimeoutException;
import java.nio.charset.StandardCharsets;
import java.time.Duration;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

final class ArtifactClientTest {
  private static final String PROJECT = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String REV = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  private static final String TOKEN = "synthetic-secret";

  private static void restore(String key, String old) {
    if (old == null) System.clearProperty(key); else System.setProperty(key, old);
  }

  @Test void boundedAuthenticatedReadsValidateIdentityAndPagination() throws Exception {
    AtomicReference<String> body = new AtomicReference<>("{}");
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
        byte[] bytes = body.get().getBytes(StandardCharsets.UTF_8);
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
      body.set("{\"sessionId\":\"s +/?\",\"projectId\":\"" + PROJECT + "\"}");
      assertEquals(PROJECT, client.artifactProject(target, "s +/?"));
      assertEquals("/v1/session/project?sessionId=s+%2B%2F%3F", uri.get());
      body.set("{\"artifacts\":[{\"name\":\"STATE.md\",\"revision\":\"" + REV + "\"}],\"next_cursor\":null}");
      assertEquals("STATE.md", client.artifacts(target, PROJECT, null).artifacts().get(0).name());
      assertEquals("/v1/projects/" + PROJECT + "/artifact-pages?limit=50", uri.get());
      List<String> entries = new ArrayList<>();
      for (int i = 0; i < 50; i++)
        entries.add("{\"name\":\"a" + String.format("%02d", i) + "\",\"revision\":\"" + REV + "\"}");
      body.set("{\"artifacts\":[" + String.join(",", entries) + "],\"next_cursor\":\"a49\"}");
      assertEquals("a49", client.artifacts(target, PROJECT, null).nextCursor());
      body.set("{\"artifacts\":[{\"name\":\"b\",\"revision\":\"" + REV + "\"}],\"next_cursor\":null}");
      assertEquals("b", client.artifacts(target, PROJECT, "a49").artifacts().get(0).name());
      assertTrue(uri.get().endsWith("&after=a49"));
      for (String invalid : List.of(
          "{\"artifacts\":[]}",
          "{\"artifacts\":[],\"next_cursor\":\"a\"}",
          "{\"artifacts\":[" + entries.get(0) + "],\"next_cursor\":\"a00\"}",
          "{\"artifacts\":[" + entries.get(1) + "," + entries.get(0) + "],\"next_cursor\":null}",
          "{\"artifacts\":[" + entries.get(0) + "],\"next_cursor\":null}")) {
        body.set(invalid);
        assertThrows(IOException.class, () -> client.artifacts(target, PROJECT, "a00"));
      }
      assertThrows(IllegalArgumentException.class, () -> client.artifacts(target, PROJECT, "../bad"));
      body.set("{\"revisions\":[\"" + REV + "\"],\"next_cursor\":null}");
      assertEquals(List.of(REV), client.artifactHistory(target, PROJECT, "STATE.md", null).revisions());
      assertEquals("/v1/projects/" + PROJECT + "/artifacts/STATE.md/revisions?limit=50", uri.get());
      body.set("{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"name\":\"STATE.md\","
          + "\"revision\":\"" + REV + "\",\"text\":\"Å\\ntext\"}");
      assertEquals("Å\ntext", client.artifactRevision(target, PROJECT, "STATE.md", REV).text());
      assertTrue(uri.get().endsWith("/revisions/" + REV));
      int count = requests.get();
      assertThrows(IllegalArgumentException.class, () -> client.artifactHistory(target, PROJECT, "../evil", null));
      assertThrows(IllegalArgumentException.class, () -> client.artifactRevision(target, PROJECT, "ok", "x/y"));
      assertThrows(IllegalArgumentException.class, () -> client.artifacts(target, PROJECT.toUpperCase(), null));
      assertEquals(count, requests.get());

      for (String invalid : List.of(
          "{\"artifacts\":[{\"name\":\"x/y\",\"revision\":\"" + REV + "\"}],\"next_cursor\":null}",
          "{\"artifacts\":[{\"name\":\"a\",\"revision\":\"" + REV + "\"},{\"name\":\"a\",\"revision\":\"" + REV + "\"}],\"next_cursor\":null}",
          "{\"artifacts\":[]} {\"secret\":\"" + TOKEN + "\"}",
          "{\"artifacts\":[],\"artifacts\":[]}")) {
        body.set(invalid);
        IOException error = assertThrows(IOException.class, () -> client.artifacts(target, PROJECT, null));
        assertFalse(error.toString().contains(TOKEN));
      }
      for (String invalid : List.of(
          "{\"revisions\":[\"" + REV + "\",\"" + REV + "\"],\"next_cursor\":null}",
          "{\"revisions\":[\"" + REV + "\"],\"next_cursor\":\"" + REV + "\"}",
          "{\"revisions\":[],\"next_cursor\":null}", "{\"revisions\":[\"" + REV + "\"]}")) {
        body.set(invalid);
        assertThrows(IOException.class, () -> client.artifactHistory(target, PROJECT, "a", null));
      }
      List<String> revisions = new ArrayList<>();
      for (int i = 0; i < 50; i++) revisions.add(String.format("00000000-0000-4000-8000-%012d", i));
      body.set("{\"revisions\":[\"" + String.join("\",\"", revisions) + "\"],\"next_cursor\":\""
          + revisions.get(49) + "\"}");
      assertEquals(revisions.get(49), client.artifactHistory(target, PROJECT, "a", null).nextCursor());
      body.set("{\"revisions\":[\"" + REV + "\"],\"next_cursor\":null}");
      client.artifactHistory(target, PROJECT, "a", revisions.get(49));
      assertTrue(uri.get().endsWith("&before=" + revisions.get(49)));
      body.set("{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"name\":\"wrong\","
          + "\"revision\":\"" + REV + "\",\"text\":\"x\"}");
      assertThrows(IOException.class, () -> client.artifactRevision(target, PROJECT, "a", REV));
      body.set("{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"name\":\"a\","
          + "\"revision\":\"" + REV + "\",\"text\":\"" + "å".repeat(2049) + "\"}");
      assertThrows(IOException.class, () -> client.artifactRevision(target, PROJECT, "a", REV));
      body.set("{\"artifacts\":[],\"padding\":\"" + "x".repeat(132000) + "\"}");
      assertThrows(IOException.class, () -> client.artifacts(target, PROJECT, null));
      String entry = "{\"name\":\"a\",\"revision\":\"" + REV + "\"}";
      body.set("{\"artifacts\":[" + String.join(",", java.util.Collections.nCopies(513, entry)) + "]}");
      assertThrows(IOException.class, () -> client.artifacts(target, PROJECT, null));
      body.set(TOKEN);
      for (int code : new int[]{302, 401, 404, 503}) {
        status.set(code);
        AgentClient.ApiException error = assertThrows(AgentClient.ApiException.class,
            () -> client.artifacts(target, PROJECT, null));
        assertEquals(code, error.status()); assertFalse(error.toString().contains(TOKEN));
      }
      System.setProperty("jaine.agent.token", "changed");
      count = requests.get();
      assertThrows(IOException.class, () -> client.artifacts(target, PROJECT, null));
      assertEquals(count, requests.get());
    } finally {
      server.stop(0);
      restore("jaine.agent.baseUrl", url); restore("jaine.agent.token", token);
    }
  }

  @Test void legacyFallbackOnlyOnFirstPage404AndPreservesLegacyErrors() throws Exception {
    AtomicInteger pageStatus = new AtomicInteger(404), legacyStatus = new AtomicInteger(200);
    AtomicInteger pageRequests = new AtomicInteger(), legacyRequests = new AtomicInteger();
    AtomicReference<String> legacyBody = new AtomicReference<>("{\"artifacts\":[]}");
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/", e -> {
      try {
        assertEquals("Bearer " + TOKEN, e.getRequestHeaders().getFirst("Authorization"));
        assertEquals("no-store", e.getRequestHeaders().getFirst("Cache-Control"));
        boolean page = e.getRequestURI().getPath().endsWith("/artifact-pages");
        if (page) pageRequests.incrementAndGet(); else {
          assertEquals("/v1/projects/" + PROJECT + "/artifacts", e.getRequestURI().getPath());
          legacyRequests.incrementAndGet();
        }
        byte[] bytes = (page ? "{}" : legacyBody.get()).getBytes(StandardCharsets.UTF_8);
        e.sendResponseHeaders(page ? pageStatus.get() : legacyStatus.get(), bytes.length);
        e.getResponseBody().write(bytes); e.close();
      } catch (IOException ignored) { e.close(); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    try {
      AgentClient client = new AgentClient();
      AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
      List<String> entries = new ArrayList<>();
      for (int i = 0; i < 513; i++)
        entries.add("{\"name\":\"a" + String.format("%03d", i) + "\",\"revision\":\"" + REV + "\"}");
      legacyBody.set("{\"artifacts\":[" + String.join(",", entries.subList(0, 512)) + "]}");
      AgentClient.ArtifactListPage result = client.artifacts(target, PROJECT, null);
      assertTrue(result.legacy()); assertNull(result.nextCursor()); assertEquals(512, result.artifacts().size());
      assertEquals("a511", result.artifacts().get(511).name());
      legacyBody.set("{\"artifacts\":[" + String.join(",", entries) + "]}");
      assertThrows(AgentClient.LegacyArtifactListException.class, () -> client.artifacts(target, PROJECT, null));
      String prefix = "{\"artifacts\":[],\"padding\":\"", suffix = "\"}";
      int padding = 128 * 1024 - prefix.length() - suffix.length();
      legacyBody.set(prefix + "x".repeat(padding) + suffix);
      assertTrue(client.artifacts(target, PROJECT, null).legacy());
      legacyBody.set(prefix + "x".repeat(padding + 1) + suffix);
      assertThrows(AgentClient.LegacyArtifactListException.class, () -> client.artifacts(target, PROJECT, null));
      legacyStatus.set(503);
      assertEquals(503, assertThrows(AgentClient.ApiException.class,
          () -> client.artifacts(target, PROJECT, null)).status());
      legacyStatus.set(200);
      legacyBody.set("{\"artifacts\":[" + entries.get(0) + "," + entries.get(0) + "]}");
      assertThrows(AgentClient.LegacyArtifactListException.class, () -> client.artifacts(target, PROJECT, null));
      legacyBody.set("{\"artifacts\":[]}");
      for (int code : new int[]{401, 404, 503}) {
        legacyStatus.set(code);
        AgentClient.ApiException error = assertThrows(AgentClient.ApiException.class,
            () -> client.artifacts(target, PROJECT, null));
        assertEquals(code, error.status());
      }
      legacyStatus.set(200);
      int previous = legacyRequests.get();
      for (int code : new int[]{302, 400, 401, 403, 500, 503}) {
        pageStatus.set(code);
        AgentClient.ApiException error = assertThrows(AgentClient.ApiException.class,
            () -> client.artifacts(target, PROJECT, null));
        assertEquals(code, error.status());
      }
      assertEquals(previous, legacyRequests.get());
      pageStatus.set(200);
      assertThrows(IOException.class, () -> client.artifacts(target, PROJECT, null));
      assertEquals(previous, legacyRequests.get());
      pageStatus.set(404);
      assertEquals(404, assertThrows(AgentClient.ApiException.class,
          () -> client.artifacts(target, PROJECT, "a000")).status());
      assertEquals(previous, legacyRequests.get());
      assertTrue(pageRequests.get() > legacyRequests.get());
    } finally {
      server.stop(0);
      restore("jaine.agent.baseUrl", url); restore("jaine.agent.token", token);
    }

  }

  @Test void legacyTransportTimeoutAndConfigurationErrorsAreNotListLimits() throws Exception {
    AtomicInteger mode = new AtomicInteger();
    CountDownLatch release = new CountDownLatch(1);
    var executor = Executors.newCachedThreadPool();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.setExecutor(executor);
    server.createContext("/", e -> {
      try {
        if (e.getRequestURI().getPath().endsWith("/artifact-pages")) {
          if (mode.get() == 2) System.setProperty("jaine.agent.token", "changed");
          e.sendResponseHeaders(404, -1);
        } else if (mode.get() == 0) {
          release.await(5, TimeUnit.SECONDS);
        } else {
          e.sendResponseHeaders(200, 30);
          e.getResponseBody().write("incomplete".getBytes(StandardCharsets.UTF_8));
        }
      } catch (InterruptedException ignored) {
        Thread.currentThread().interrupt();
      } catch (IOException ignored) {
      } finally { e.close(); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    try {
      AgentClient client = new AgentClient(Duration.ofMillis(500));
      AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
      IOException timeout = assertThrows(IOException.class, () -> client.artifacts(target, PROJECT, null));
      assertInstanceOf(HttpTimeoutException.class, timeout);
      assertEquals("Agentens tidsgräns överskreds", timeout.getMessage());
      assertNull(timeout.getCause());
      assertFalse(timeout instanceof AgentClient.LegacyArtifactListException);
      release.countDown();
      mode.set(1);
      IOException transport = assertThrows(IOException.class, () -> client.artifacts(target, PROJECT, null));
      assertInstanceOf(AgentClient.ArtifactTransportException.class, transport);
      assertEquals("Anslutningen till agenten misslyckades", transport.getMessage());
      assertNull(transport.getCause());
      mode.set(2);
      IOException config = assertThrows(IOException.class, () -> client.artifacts(target, PROJECT, null));
      assertEquals("Agentens konfiguration har ändrats", config.getMessage());
      assertFalse(config instanceof AgentClient.LegacyArtifactListException);
    } finally {
      release.countDown(); server.stop(0); executor.shutdownNow();
      restore("jaine.agent.baseUrl", url); restore("jaine.agent.token", token);
    }
  }
}
