package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.awt.SecondaryLoop;
import java.awt.Toolkit;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import javax.swing.JButton;
import javax.swing.JPanel;
import javax.swing.SwingUtilities;
import org.junit.jupiter.api.Test;
import se.conciliate.extensions.store.MTRepository;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.store.event.MTRepositoryStateListener;

import static org.junit.jupiter.api.Assertions.*;

final class SessionHistoryTest {
  private static final String A = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String B = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  private static Object field(Object object, String name) throws Exception {
    Field field = object.getClass().getDeclaredField(name);
    field.setAccessible(true);
    return field.get(object);
  }
  private static MTRepository repo(String id) {
    return (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[] {MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> id;
          case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
  }
  private static void click(JaineChatPanel panel) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JButton) field(panel, "browseHistory")).doClick(); }
      catch (Exception ex) { throw new RuntimeException(ex); }
    });
  }
  private static void ready(JaineChatPanel panel) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<Boolean> enabled = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try { enabled.set(((JButton) field(panel, "browseHistory")).isEnabled()); }
        catch (Exception ex) { throw new RuntimeException(ex); }
      });
      if (enabled.get()) return;
      Thread.sleep(20);
    }
    fail("UI remained busy");
  }
  private static void restore(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }

  @Test void verifiedHistoryAndStaleResults() throws Exception {
    AtomicReference<MTRepository> active = new AtomicReference<>(repo(A));
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[] {MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> active.get();
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
          case "removeRepositoryStateListener" -> { listener.set(null); yield null; }
          default -> throw new UnsupportedOperationException(m.getName());
        });
    AtomicReference<String> body = new AtomicReference<>(
        "{\"sessionId\":\"s & 1\",\"repositoryId\":\"" + A + "\",\"turns\":[{\"role\":\"user\",\"content\":\"synthetic private\"}]}");
    AtomicInteger status = new AtomicInteger(200);
    AtomicReference<CountDownLatch> started = new AtomicReference<>(), release = new AtomicReference<>();
    var executor = Executors.newCachedThreadPool();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.setExecutor(executor);
    server.createContext("/", e -> {
      try {
        if (e.getRequestURI().getPath().equals("/health")) {
          e.sendResponseHeaders(200, 0); e.close(); return;
        }
        if (e.getRequestURI().getPath().equals("/v1/session/repository-sessions")) {
          e.sendResponseHeaders(404, -1); e.close(); return;
        }
        if (e.getRequestURI().getPath().equals("/v1/session/repository-history-pages")) {
          e.sendResponseHeaders(404, -1); e.close(); return;
        }
        assertEquals("/v1/session/repository-history", e.getRequestURI().getPath());
        assertEquals("Bearer synthetic-token", e.getRequestHeaders().getFirst("Authorization"));
        assertTrue(e.getRequestURI().getRawQuery().contains("sessionId=s+%26+1"));
        if (started.get() != null) {
          started.get().countDown(); release.get().await(5, TimeUnit.SECONDS);
        }
        byte[] bytes = body.get().getBytes(StandardCharsets.UTF_8);
        e.sendResponseHeaders(status.get(), bytes.length); e.getResponseBody().write(bytes); e.close();
      } catch (Exception ex) { e.close(); }
    });
    server.start();
    String oldUrl = System.getProperty("jaine.agent.baseUrl"), oldToken = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", "synthetic-token");
    AtomicReference<JaineChatPanel> panel = new AtomicReference<>();
    AtomicReference<String> shown = new AtomicReference<>();
    AtomicInteger displays = new AtomicInteger();
    try {
      AgentClient client = new AgentClient();
      AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
      assertEquals("synthetic private", client.repositoryHistory(target, "s & 1", A).get(0).content());
      body.set("{\"sessionId\":\"s & 1\",\"turns\":[]}");
      assertThrows(java.io.IOException.class, () -> client.repositoryHistory(target, "s & 1", A));
      body.set("{\"sessionId\":\"s & 1\",\"repositoryId\":\"" + B + "\",\"turns\":[]}");
      assertThrows(java.io.IOException.class, () -> client.repositoryHistory(target, "s & 1", A));
      body.set("{\"sessionId\":\"s & 1\",\"repositoryId\":\"" + A + "\",\"turns\":["
          + String.join(",", java.util.Collections.nCopies(17, "{\"role\":\"user\",\"content\":\"x\"}")) + "]}");
      assertThrows(java.io.IOException.class, () -> client.repositoryHistory(target, "s & 1", A));
      body.set("{\"sessionId\":\"s & 1\",\"repositoryId\":\"" + A + "\",\"turns\":[{\"role\":\"user\",\"content\":\""
          + "x".repeat(6001) + "\"}]}");
      assertThrows(java.io.IOException.class, () -> client.repositoryHistory(target, "s & 1", A));
      body.set("x".repeat(1024 * 1024 + 1));
      assertThrows(java.io.IOException.class, () -> client.repositoryHistory(target, "s & 1", A));
      body.set("{}");
      status.set(404);
      assertThrows(AgentClient.ApiException.class, () -> client.repositoryHistory(target, "s & 1", A));
      status.set(200);
      body.set("{\"sessionId\":\"s & 1\",\"repositoryId\":\"" + A + "\",\"turns\":[{\"role\":\"assistant\",\"content\":\"synthetic private\"}]}");
      SwingUtilities.invokeAndWait(() -> {
        panel.set(new JaineChatPanel(store, (p, m, i) -> null));
        panel.get().historyDialog = new JaineChatPanel.HistoryDialog() {
          public String choose(JPanel p, String current) { return "s & 1"; }
          public void show(JPanel p, String text) { shown.set(text); displays.incrementAndGet(); }
          public void close() {}
        };
      });
      click(panel.get()); ready(panel.get());
      assertTrue(shown.get().contains("synthetic private"));
      assertNull(field(panel.get(), "sessionId"));
      started.set(new CountDownLatch(1)); release.set(new CountDownLatch(1));
      click(panel.get()); assertTrue(started.get().await(5, TimeUnit.SECONDS));
      active.set(repo(B));
      listener.get().repositoryOpened(active.get(), null);
      release.get().countDown(); ready(panel.get());
      assertEquals(1, displays.get());
      started.set(new CountDownLatch(1)); release.set(new CountDownLatch(1));
      active.set(repo(A)); listener.get().repositoryOpened(active.get(), null);
      click(panel.get()); assertTrue(started.get().await(5, TimeUnit.SECONDS));
      listener.get().workspaceOpened(null);
      release.get().countDown(); ready(panel.get());
      assertEquals(1, displays.get());
      started.set(new CountDownLatch(1)); release.set(new CountDownLatch(1));
      click(panel.get()); assertTrue(started.get().await(5, TimeUnit.SECONDS));
      active.set(repo(B));
      release.get().countDown(); ready(panel.get());
      assertEquals(1, displays.get());
      active.set(repo(A)); listener.get().repositoryOpened(active.get(), null);
      started.set(new CountDownLatch(1)); release.set(new CountDownLatch(1));
      click(panel.get()); assertTrue(started.get().await(5, TimeUnit.SECONDS));
      System.setProperty("jaine.agent.token", "different-token");
      release.get().countDown(); ready(panel.get());
      assertEquals(1, displays.get());
    } finally {
      if (release.get() != null) release.get().countDown();
      if (panel.get() != null) SwingUtilities.invokeAndWait(panel.get()::dispose);
      server.stop(0); executor.shutdownNow();
      restore("jaine.agent.baseUrl", oldUrl); restore("jaine.agent.token", oldToken);
    }
  }

  private static final class OpenHistoryDialog implements JaineChatPanel.HistoryDialog {
    final CountDownLatch opened = new CountDownLatch(1);
    final CountDownLatch closed = new CountDownLatch(1);
    final AtomicReference<String> visible = new AtomicReference<>();
    private SecondaryLoop loop;
    public String choose(JPanel panel, String current) { return "session"; }
    public void show(JPanel panel, String text) {
      assertTrue(SwingUtilities.isEventDispatchThread());
      loop = Toolkit.getDefaultToolkit().getSystemEventQueue().createSecondaryLoop();
      visible.set(text);
      opened.countDown();
      assertTrue(loop.enter());
    }
    public void close() {
      assertTrue(SwingUtilities.isEventDispatchThread());
      visible.set(null);
      if (loop != null) {
        loop.exit();
        closed.countDown();
      }
    }
  }

  private static OpenHistoryDialog openHistory(JaineChatPanel panel) throws Exception {
    OpenHistoryDialog dialog = new OpenHistoryDialog();
    SwingUtilities.invokeAndWait(() -> panel.historyDialog = dialog);
    click(panel);
    assertTrue(dialog.opened.await(5, TimeUnit.SECONDS));
    assertTrue(dialog.visible.get().contains("synthetic private"));
    return dialog;
  }

  private static void assertClosed(OpenHistoryDialog dialog) throws Exception {
    assertTrue(dialog.closed.await(5, TimeUnit.SECONDS));
    assertNull(dialog.visible.get());
  }

  @Test void openHistoryClosesWhenContextOrAgentChangesOrPanelIsDisposed() throws Exception {
    AtomicReference<MTRepository> active = new AtomicReference<>(repo(A));
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[] {MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> active.get();
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
          case "removeRepositoryStateListener" -> { listener.set(null); yield null; }
          default -> throw new UnsupportedOperationException(m.getName());
        });
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/", e -> {
      if (e.getRequestURI().getPath().equals("/v1/session/repository-sessions")
          || e.getRequestURI().getPath().equals("/v1/session/repository-history-pages")) {
        e.sendResponseHeaders(404, -1); e.close(); return;
      }
      String body = e.getRequestURI().getPath().equals("/health") ? "{}"
          : "{\"sessionId\":\"session\",\"repositoryId\":\"" + A
              + "\",\"turns\":[{\"role\":\"user\",\"content\":\"synthetic private\"}]}";
      byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
      e.sendResponseHeaders(200, bytes.length); e.getResponseBody().write(bytes); e.close();
    });
    server.start();
    String oldUrl = System.getProperty("jaine.agent.baseUrl"), oldToken = System.getProperty("jaine.agent.token");
    String url = "http://127.0.0.1:" + server.getAddress().getPort();
    System.setProperty("jaine.agent.baseUrl", url);
    System.setProperty("jaine.agent.token", "synthetic-token");
    AtomicReference<JaineChatPanel> panel = new AtomicReference<>();
    try {
      SwingUtilities.invokeAndWait(() -> panel.set(new JaineChatPanel(store, (p, m, i) -> null)));
      OpenHistoryDialog dialog = openHistory(panel.get());
      active.set(repo(B));
      listener.get().repositoryOpened(active.get(), null);
      assertClosed(dialog); ready(panel.get());
      active.set(repo(A)); listener.get().repositoryOpened(active.get(), null);

      dialog = openHistory(panel.get());
      listener.get().workspaceOpened(null);
      assertClosed(dialog); ready(panel.get());

      dialog = openHistory(panel.get());
      active.set(repo(B)); // A missing event must not leave the old content on screen.
      assertClosed(dialog); ready(panel.get());
      active.set(repo(A));

      dialog = openHistory(panel.get());
      System.setProperty("jaine.agent.token", "other-token");
      assertClosed(dialog); ready(panel.get());
      System.setProperty("jaine.agent.token", "synthetic-token");

      dialog = openHistory(panel.get());
      System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:1");
      assertClosed(dialog); ready(panel.get());
      System.setProperty("jaine.agent.baseUrl", url);

      dialog = openHistory(panel.get());
      panel.get().dispose();
      assertClosed(dialog);
    } finally {
      if (panel.get() != null) SwingUtilities.invokeAndWait(panel.get()::dispose);
      server.stop(0);
      restore("jaine.agent.baseUrl", oldUrl); restore("jaine.agent.token", oldToken);
    }
  }
}
