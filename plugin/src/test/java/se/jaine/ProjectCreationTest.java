package se.jaine;

import static org.junit.jupiter.api.Assertions.*;

import com.sun.net.httpserver.HttpServer;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import javax.swing.JButton;
import javax.swing.JTextArea;
import javax.swing.SwingUtilities;
import org.junit.jupiter.api.Test;
import se.conciliate.extensions.store.MTRepository;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.store.event.MTRepositoryStateListener;

final class ProjectCreationTest {
  private static final String ID = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String CAPABILITIES = "{\"version\":1,\"projectCreation\":{\"idempotencyKey\":true}}";
  private static final String EXTENDED_CAPABILITIES =
      "{\"version\":1,\"projectCreation\":{\"idempotencyKey\":true},"
          + "\"providers\":{\"copilotChatOnly\":{\"experimental\":true,\"enabled\":true,"
          + "\"serverTokenConfigured\":false,\"verification\":\"not_checked\"}}}";

  private static Object field(Object o, String name) throws Exception {
    Field f = o.getClass().getDeclaredField(name);
    f.setAccessible(true);
    return f.get(o);
  }

  private static void click(JaineChatPanel panel) throws Exception {
    click(panel, "createProject");
  }

  private static void click(JaineChatPanel panel, String name) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JButton) field(panel, name)).doClick(); }
      catch (Exception ex) { throw new RuntimeException(ex); }
    });
  }

  private static String text(JaineChatPanel panel, String name) throws Exception {
    AtomicReference<String> result = new AtomicReference<>();
    SwingUtilities.invokeAndWait(() -> {
      try {
        Object value = field(panel, name);
        result.set(value instanceof JButton b ? b.getText() : ((JTextArea) value).getText());
      } catch (Exception ex) { throw new RuntimeException(ex); }
    });
    return result.get();
  }

  private static void waitFor(JaineChatPanel panel, String name, String expected) throws Exception {
    for (int i = 0; i < 250; i++) {
      if (text(panel, name).contains(expected)) return;
      Thread.sleep(20);
    }
    fail("Missing " + expected);
  }

  private static void restore(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }

  @Test
  void unknownOutcomeAndContextChangeRetrySameAttemptWithoutBinding() throws Exception {
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTRepository repo = (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[]{MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> ID; case "getTitle" -> "synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[]{MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> repo;
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
          case "removeRepositoryStateListener" -> { listener.set(null); yield null; }
          default -> throw new UnsupportedOperationException(m.getName());
        });
    List<String> keys = java.util.Collections.synchronizedList(new ArrayList<>());
    List<String> bodies = java.util.Collections.synchronizedList(new ArrayList<>());
    AtomicInteger created = new AtomicInteger(), unexpected = new AtomicInteger(), dialogs = new AtomicInteger();
    AtomicInteger checks = new AtomicInteger();
    CountDownLatch started = new CountDownLatch(1), release = new CountDownLatch(1);
    var executor = Executors.newCachedThreadPool();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.setExecutor(executor);
    // The panel follows changes on its own; those requests are not part of what is counted here.
    server.createContext("/v1/changes", e -> { e.sendResponseHeaders(404, -1); e.close(); });
    server.createContext("/", e -> {
      try {
        if (e.getRequestURI().getPath().equals("/health")) {
          e.sendResponseHeaders(200, 0); e.close(); return;
        }
        if (e.getRequestURI().getPath().equals("/v1/capabilities")) {
          assertEquals("GET", e.getRequestMethod());
          assertEquals("Bearer synthetic-token", e.getRequestHeaders().getFirst("Authorization"));
          checks.incrementAndGet();
          byte[] bytes = EXTENDED_CAPABILITIES.getBytes(StandardCharsets.UTF_8);
          e.sendResponseHeaders(200, bytes.length); e.getResponseBody().write(bytes); e.close(); return;
        }
        if (!e.getRequestURI().getPath().equals("/v1/projects")
            || !e.getRequestMethod().equals("POST")) { unexpected.incrementAndGet(); e.close(); return; }
        assertEquals("Bearer synthetic-token", e.getRequestHeaders().getFirst("Authorization"));
        String key = e.getRequestHeaders().getFirst("Idempotency-Key");
        keys.add(key);
        bodies.add(new String(e.getRequestBody().readAllBytes(), StandardCharsets.UTF_8));
        if (keys.size() == 1) created.incrementAndGet();
        else assertEquals(keys.get(0), key);
        if (keys.size() == 1) {
          e.sendResponseHeaders(503, -1); e.close(); // Agent committed despite the error.
          return;
        }
        if (keys.size() == 2) {
          started.countDown();
          assertTrue(release.await(5, TimeUnit.SECONDS));
          e.sendResponseHeaders(503, -1); e.close();
          return;
        }
        byte[] response = ("{\"version\":1,\"id\":\"" + ID
            + "\",\"definition\":{\"name\":\"Å\\\"test\",\"description\":\"\"}}")
            .getBytes(StandardCharsets.UTF_8);
        e.sendResponseHeaders(201, response.length);
        e.getResponseBody().write(response); e.close();
      } catch (Exception ex) { throw new RuntimeException(ex); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", "synthetic-token");
    AtomicReference<JaineChatPanel> panel = new AtomicReference<>();
    try {
      SwingUtilities.invokeAndWait(() -> panel.set(new JaineChatPanel(store, (p, m, i) -> null,
          (p, m, c, i) -> null, (p, retry) -> {
            assertTrue(SwingUtilities.isEventDispatchThread());
            assertEquals(dialogs.getAndIncrement() > 0, retry);
            return retry ? "" : "Å\"test";
          })));
      click(panel.get());
      waitFor(panel.get(), "history", "utfall är okänt");
      click(panel.get());
      assertTrue(started.await(5, TimeUnit.SECONDS));
      SwingUtilities.invokeAndWait(() -> listener.get().workspaceOpened(null));
      release.countDown();
      for (int i = 0; i < 250; i++) {
        AtomicReference<Boolean> enabled = new AtomicReference<>();
        SwingUtilities.invokeAndWait(() -> {
          try { enabled.set(((JButton) field(panel.get(), "createProject")).isEnabled()); }
          catch (Exception ex) { throw new RuntimeException(ex); }
        });
        if (enabled.get()) break;
        Thread.sleep(20);
      }
      assertEquals("Återuppta projekt", text(panel.get(), "createProject"));
      assertFalse(text(panel.get(), "history").contains("Lokalt JAIne-projekt skapat"));
      click(panel.get());
      waitFor(panel.get(), "history", "Lokalt JAIne-projekt skapat");
      assertEquals(1, created.get());
      assertEquals(3, keys.size());
      assertEquals(3, checks.get());
      assertTrue(keys.stream().allMatch(keys.get(0)::equals));
      assertTrue(bodies.stream().allMatch(bodies.get(0)::equals));
      assertEquals("{\"name\":\"Å\\\"test\",\"description\":\"\"}", bodies.get(0));
      assertEquals(0, unexpected.get());
      assertNull(field(panel.get(), "sessionId"));
    } finally {
      release.countDown();
      if (panel.get() != null) SwingUtilities.invokeAndWait(panel.get()::dispose);
      server.stop(0); executor.shutdownNow();
      restore("jaine.agent.baseUrl", url); restore("jaine.agent.token", token);
    }
  }

  @Test
  void rejectsBadNamesAndChangingAgentBeforeRetry() throws Exception {
    assertThrows(IllegalArgumentException.class, () -> AgentClient.ProjectCreation.start("   "));
    assertThrows(IllegalArgumentException.class, () -> AgentClient.ProjectCreation.start("\u00a0"));
    assertThrows(IllegalArgumentException.class, () -> AgentClient.ProjectCreation.start("\ud800"));
    assertThrows(IllegalArgumentException.class, () -> AgentClient.ProjectCreation.start("å".repeat(129)));
    String url = System.getProperty("jaine.agent.baseUrl");
    try {
      System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:1");
      AgentClient.ProjectCreation attempt = AgentClient.ProjectCreation.start("synthetic");
      System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:2");
      assertThrows(java.io.IOException.class, () -> new AgentClient().createProject(attempt));
    } finally { restore("jaine.agent.baseUrl", url); }
  }

  @Test
  void rejectsUntrustedCreationResponsesAndReusesKey() throws Exception {
    AtomicReference<String> response = new AtomicReference<>();
    List<String> keys = java.util.Collections.synchronizedList(new ArrayList<>());
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/v1/projects", e -> {
      keys.add(e.getRequestHeaders().getFirst("Idempotency-Key"));
      byte[] bytes = response.get().getBytes(StandardCharsets.UTF_8);
      e.sendResponseHeaders(201, bytes.length); e.getResponseBody().write(bytes); e.close();
    });
    server.createContext("/v1/capabilities", e -> {
      byte[] bytes = CAPABILITIES.getBytes(StandardCharsets.UTF_8);
      e.sendResponseHeaders(200, bytes.length); e.getResponseBody().write(bytes); e.close();
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", "synthetic-token");
    try {
      AgentClient client = new AgentClient();
      AgentClient.ProjectCreation attempt = AgentClient.ProjectCreation.start("name");
      String valid = "{\"version\":1,\"id\":\"" + ID
          + "\",\"definition\":{\"name\":\"name\",\"description\":\"\"}}";
      for (String invalid : List.of("{}", valid + " {}", valid.replace("\"name\"", "\"other\""),
          valid.replace(ID, ID.toUpperCase()), valid.replace("\"version\":1", "\"version\":1,\"version\":1"),
          "{\"synthetic-token\":")) {
        response.set(invalid);
        Exception ex = assertThrows(java.io.IOException.class, () -> client.createProject(attempt));
        assertFalse(ex.getMessage().contains("synthetic-token"));
      }
      response.set(valid);
      assertEquals(ID, client.createProject(attempt).id());
      assertTrue(keys.stream().allMatch(attempt.key()::equals));
      assertFalse(attempt.toString().contains("synthetic-token"));
    } finally {
      server.stop(0);
      restore("jaine.agent.baseUrl", url); restore("jaine.agent.token", token);
    }

  }

  @Test
  void checksCapabilitiesBeforeEveryPostAndFailsClosedOnAgentChange() throws Exception {
    AtomicReference<String> capabilities = new AtomicReference<>(CAPABILITIES);
    AtomicBoolean switchTarget = new AtomicBoolean();
    AtomicInteger capabilityStatus = new AtomicInteger(200), posts = new AtomicInteger();
    AtomicInteger postStatus = new AtomicInteger(201);
    List<String> keys = java.util.Collections.synchronizedList(new ArrayList<>());
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/v1/capabilities", e -> {
      assertEquals("Bearer synthetic-token", e.getRequestHeaders().getFirst("Authorization"));
      assertEquals("no-store", e.getRequestHeaders().getFirst("Cache-Control"));
      if (switchTarget.get()) System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:2");
      byte[] bytes = capabilities.get().getBytes(StandardCharsets.UTF_8);
      e.sendResponseHeaders(capabilityStatus.get(), bytes.length); e.getResponseBody().write(bytes); e.close();
    });
    server.createContext("/v1/projects", e -> {
      posts.incrementAndGet();
      keys.add(e.getRequestHeaders().getFirst("Idempotency-Key"));
      byte[] bytes = ("{\"version\":1,\"id\":\"" + ID
          + "\",\"definition\":{\"name\":\"name\",\"description\":\"\"}}").getBytes(StandardCharsets.UTF_8);
      e.sendResponseHeaders(postStatus.get(), bytes.length); e.getResponseBody().write(bytes); e.close();
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", "synthetic-token");
    try {
      AgentClient client = new AgentClient();
      AgentClient.ProjectCreation attempt = AgentClient.ProjectCreation.start("name");
      for (String invalid : List.of("{}", "{\"version\":1}", "{\"version\":1,\"projectCreation\":{}}",
          "{\"version\":1,\"projectCreation\":{\"idempotencyKey\":false}}",
          "{\"version\":1,\"projectCreation\":{\"idempotencyKey\":\"true\"}}",
          CAPABILITIES + " {}", "{\"version\":1,\"version\":1,\"projectCreation\":{\"idempotencyKey\":true}}")) {
        capabilities.set(invalid);
        assertThrows(AgentClient.PreflightException.class, () -> client.createProject(attempt));
      }
      capabilityStatus.set(404); capabilities.set(CAPABILITIES);
      assertThrows(AgentClient.PreflightException.class, () -> client.createProject(attempt));
      capabilityStatus.set(401);
      assertThrows(AgentClient.PreflightException.class, () -> client.createProject(attempt));
      assertEquals(0, posts.get());
      capabilityStatus.set(200);
      switchTarget.set(true);
      assertThrows(AgentClient.PreflightException.class, () -> client.createProject(attempt));
      assertEquals(0, posts.get());
      switchTarget.set(false);
      System.setProperty("jaine.agent.baseUrl", attempt.baseUrl());
      postStatus.set(503);
      assertEquals(503, assertThrows(AgentClient.ApiException.class, () -> client.createProject(attempt)).status());
      assertEquals(1, posts.get());
      // The endpoint now represents an older replacement agent.
      capabilityStatus.set(404);
      postStatus.set(201);
      assertThrows(AgentClient.PreflightException.class, () -> client.createProject(attempt));
      assertEquals(1, posts.get());
      capabilityStatus.set(200);
      assertEquals(ID, client.createProject(attempt).id());
      assertEquals(List.of(attempt.key(), attempt.key()), keys);
      System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:2");
      assertThrows(AgentClient.PreflightException.class, () -> client.createProject(attempt));
      System.setProperty("jaine.agent.baseUrl", attempt.baseUrl());
      System.setProperty("jaine.agent.token", "other-token");
      assertThrows(AgentClient.PreflightException.class, () -> client.createProject(attempt));
      assertEquals(2, posts.get());
    } finally {
      server.stop(0);
      restore("jaine.agent.baseUrl", url); restore("jaine.agent.token", token);
    }
  }

  @Test
  void changedContextDuringCapabilityCheckPreventsPost() throws Exception {
    AtomicInteger checks = new AtomicInteger(), posts = new AtomicInteger();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/v1/capabilities", e -> {
      byte[] bytes = CAPABILITIES.getBytes(StandardCharsets.UTF_8);
      e.sendResponseHeaders(200, bytes.length); e.getResponseBody().write(bytes); e.close();
    });
    server.createContext("/v1/projects", e -> { posts.incrementAndGet(); e.close(); });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    try {
      AgentClient client = new AgentClient();
      AgentClient.ProjectCreation attempt = AgentClient.ProjectCreation.start("name");
      assertThrows(AgentClient.PreflightException.class,
          () -> client.createProject(attempt, () -> checks.incrementAndGet() == 1));
      assertEquals(2, checks.get());
      assertEquals(0, posts.get());
    } finally { server.stop(0); restore("jaine.agent.baseUrl", url); }
  }

  @Test
  void rejectionAndExplicitAbandonPreserveEarlierUnknownOutcome() throws Exception {
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[]{MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> null;
          case "addRepositoryStateListener", "removeRepositoryStateListener" -> null;
          default -> throw new UnsupportedOperationException(m.getName());
        });
    AtomicInteger status = new AtomicInteger(400), confirms = new AtomicInteger(), capStatus = new AtomicInteger(200);
    List<String> keys = java.util.Collections.synchronizedList(new ArrayList<>());
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/health", e -> { e.sendResponseHeaders(200, -1); e.close(); });
    server.createContext("/v1/capabilities", e -> {
      byte[] bytes = CAPABILITIES.getBytes(StandardCharsets.UTF_8);
      e.sendResponseHeaders(capStatus.get(), bytes.length); e.getResponseBody().write(bytes); e.close();
    });
    server.createContext("/v1/projects", e -> {
      keys.add(e.getRequestHeaders().getFirst("Idempotency-Key"));
      e.sendResponseHeaders(status.get(), -1); e.close();
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", "synthetic-token");
    AtomicReference<JaineChatPanel> panel = new AtomicReference<>();
    try {
      SwingUtilities.invokeAndWait(() -> panel.set(new JaineChatPanel(store, (p, m, i) -> null,
          (p, m, c, i) -> null, (p, retry) -> retry ? "" : "name",
          p -> confirms.incrementAndGet() == 2)));
      click(panel.get());
      waitFor(panel.get(), "history", "Agenten avvisade projektdefinitionen eller nyckeln (HTTP 400)");
      assertEquals("Skapa projekt", text(panel.get(), "createProject"));
      status.set(503);
      click(panel.get());
      waitFor(panel.get(), "history", "utfall är okänt");
      capStatus.set(404);
      click(panel.get());
      waitFor(panel.get(), "history", "Kapabilitetskontrollen avvisades (HTTP 404)");
      assertEquals("Återuppta projekt", text(panel.get(), "createProject"));
      assertEquals(2, keys.size());
      capStatus.set(200);
      status.set(409);
      click(panel.get());
      waitFor(panel.get(), "history", "Nyckeln används redan för en annan projektdefinition (HTTP 409)");
      assertEquals("Återuppta projekt", text(panel.get(), "createProject"));
      assertNotEquals(keys.get(0), keys.get(1));
      assertEquals(keys.get(1), keys.get(2));
      click(panel.get(), "abandonProject");
      assertEquals("Återuppta projekt", text(panel.get(), "createProject"));
      click(panel.get(), "abandonProject");
      waitFor(panel.get(), "history", "Försöket har övergetts");
      assertEquals("Skapa projekt", text(panel.get(), "createProject"));
      assertFalse(text(panel.get(), "history").contains("synthetic-token"));
    } finally {
      if (panel.get() != null) SwingUtilities.invokeAndWait(panel.get()::dispose);
      server.stop(0);
      restore("jaine.agent.baseUrl", url); restore("jaine.agent.token", token);
    }
  }
}
