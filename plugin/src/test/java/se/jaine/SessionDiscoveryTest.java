package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.awt.SecondaryLoop;
import java.awt.Toolkit;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import javax.swing.JButton;
import javax.swing.JPanel;
import javax.swing.JTextArea;
import javax.swing.SwingUtilities;
import org.junit.jupiter.api.Test;
import se.conciliate.extensions.store.MTRepository;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.store.event.MTRepositoryStateListener;

import static org.junit.jupiter.api.Assertions.*;

final class SessionDiscoveryTest {
  private static final String REPO = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static String id(int n) { return String.format("00000000-0000-4000-8000-%012d", n); }
  private static String page(String ids, String cursor) {
    return "{\"repositoryId\":\"" + REPO + "\",\"sessionIds\":[" + ids
        + "],\"nextCursor\":" + (cursor == null ? "null" : "\"" + cursor + "\"") + "}";
  }
  private static Object field(Object o, String name) throws Exception {
    Field f = o.getClass().getDeclaredField(name); f.setAccessible(true); return f.get(o);
  }
  private static MTRepository repo(String id) {
    return (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[] {MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> id;
          case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
  }
  private static void ready(JaineChatPanel panel) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<Boolean> enabled = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try { enabled.set(((JButton) field(panel, "browseHistory")).isEnabled()); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      if (enabled.get()) return;
      Thread.sleep(20);
    }
    fail("UI remained busy");
  }
  private static void click(JaineChatPanel panel) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JButton) field(panel, "browseHistory")).doClick(); }
      catch (Exception e) { throw new RuntimeException(e); }
    });
  }
  private static void restore(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }

  @Test void discoveryValidationAndPagedSelection() throws Exception {
    AtomicReference<String> response = new AtomicReference<>("");
    AtomicInteger status = new AtomicInteger(200), historyCalls = new AtomicInteger();
    AtomicReference<String> query = new AtomicReference<>();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    // The panel follows changes on its own; those requests are not part of what is counted here.
    server.createContext("/v1/changes", e -> { e.sendResponseHeaders(404, -1); e.close(); });
    server.createContext("/", e -> {
      String path = e.getRequestURI().getPath();
      String body;
      int code = 200;
      if (path.equals("/health")) body = "{}";
      else if (path.equals("/v1/session/repository-history-pages")) {
        e.sendResponseHeaders(404, -1); e.close(); return;
      }
      else if (path.equals("/v1/session/repository-sessions")) {
        query.set(e.getRequestURI().getRawQuery());
        if (!"Bearer synthetic".equals(e.getRequestHeaders().getFirst("Authorization"))) {
          e.sendResponseHeaders(401, -1); e.close(); return;
        }
        body = response.get(); code = status.get();
      } else {
        historyCalls.incrementAndGet();
        body = "{\"sessionId\":\"" + id(101) + "\",\"repositoryId\":\"" + REPO
            + "\",\"turns\":[{\"role\":\"user\",\"content\":\"synthetic turn\"}]}";
      }
      byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
      e.sendResponseHeaders(code, bytes.length); e.getResponseBody().write(bytes); e.close();
    });
    server.start();
    String oldUrl = System.getProperty("jaine.agent.baseUrl"), oldToken = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", "synthetic");
    AtomicReference<JaineChatPanel> panel = new AtomicReference<>();
    try {
      AgentClient client = new AgentClient();
      AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
      ArrayList<String> ids = new ArrayList<>();
      for (int i = 1; i <= 100; i++) ids.add("\"" + id(i) + "\"");
      String first = page(String.join(",", ids), id(100));
      response.set(first);
      assertEquals(100, client.repositorySessions(target, REPO, null).sessionIds().size());
      assertEquals(id(100), client.repositorySessions(target, REPO, null).nextCursor());
      response.set(page("\"" + id(101) + "\"", null));
      assertEquals(id(101), client.repositorySessions(target, REPO, id(100)).sessionIds().get(0));
      assertTrue(query.get().contains("after=" + id(100)));
      for (String invalid : new String[] {
          page("\"legacy\"", null), page("\"" + id(1) + "\"", id(1)),
          page("\"" + id(2) + "\",\"" + id(1) + "\"", null),
          page("\"" + id(1) + "\",\"" + id(1) + "\"", null),
          page(String.join(",", ids) + ",\"" + id(101) + "\"", null),
          "{\"repositoryId\":\"wrong\",\"sessionIds\":[],\"nextCursor\":null}",
          "{\"repositoryId\":\"" + REPO + "\",\"sessionIds\":[]}",
          "x".repeat(128 * 1024 + 1) }) {
        response.set(invalid);
        assertThrows(java.io.IOException.class, () -> client.repositorySessions(target, REPO, null));
      }
      response.set(page("\"" + id(100) + "\"", null));
      assertThrows(java.io.IOException.class, () -> client.repositorySessions(target, REPO, id(100)));
      status.set(503); response.set("secret from server");
      assertFalse(assertThrows(AgentClient.ApiException.class,
          () -> client.repositorySessions(target, REPO, null)).getMessage().contains("secret"));
      status.set(200); response.set(first);
      MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
          new Class<?>[] {MTStore.class}, (p, m, a) -> switch (m.getName()) {
            case "getCurrentRepository" -> repo(REPO);
            case "addRepositoryStateListener", "removeRepositoryStateListener" -> null;
            default -> throw new UnsupportedOperationException(m.getName());
          });
      AtomicInteger pages = new AtomicInteger();
      AtomicReference<String> shown = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        panel.set(new JaineChatPanel(store, (p, m, i) -> null));
        panel.get().historyDialog = new JaineChatPanel.HistoryDialog() {
          public Object choosePage(JPanel p, String message, Object[] options) {
            if (pages.getAndIncrement() == 0) {
              response.set(page("\"" + id(101) + "\"", null));
              return options[100];
            }
            return options[0];
          }
          public String choose(JPanel p, String current) { fail("unexpected manual entry"); return null; }
          public void show(JPanel p, String text) { shown.set(text); }
          public void close() {}
        };
      });
      click(panel.get()); ready(panel.get());
      assertEquals(2, pages.get());
      assertTrue(shown.get().contains("synthetic turn"));
      assertEquals(1, historyCalls.get());
      assertNull(field(panel.get(), "sessionId"));
      assertFalse(((JTextArea) field(panel.get(), "history")).getText().contains("synthetic turn"));
      status.set(503); response.set("secret from server");
      click(panel.get()); ready(panel.get());
      String ui = ((JTextArea) field(panel.get(), "history")).getText();
      assertTrue(ui.contains("Kunde inte lista sessioner"));
      assertFalse(ui.contains("secret from server"));
      assertEquals(1, historyCalls.get());

      AtomicInteger manual = new AtomicInteger();
      SwingUtilities.invokeAndWait(() -> panel.get().historyDialog = new JaineChatPanel.HistoryDialog() {
        public String choose(JPanel p, String current) { manual.incrementAndGet(); return id(101); }
        public void show(JPanel p, String text) { shown.set(text); }
        public void close() {}
      });
      status.set(404);
      click(panel.get()); ready(panel.get());
      assertEquals(1, manual.get());
      assertEquals(2, historyCalls.get());
      assertTrue(((JTextArea) field(panel.get(), "history")).getText().contains("saknar sessionsupptäckt"));

      status.set(200); response.set(first);
      SwingUtilities.invokeAndWait(() -> panel.get().historyDialog = new JaineChatPanel.HistoryDialog() {
        public Object choosePage(JPanel p, String message, Object[] options) {
          status.set(404); return options[100];
        }
        public String choose(JPanel p, String current) { manual.incrementAndGet(); return id(101); }
        public void show(JPanel p, String text) { fail("unexpected history"); }
        public void close() {}
      });
      click(panel.get()); ready(panel.get());
      assertEquals(1, manual.get(), "later 404 must not be interpreted as unsupported discovery");
      assertEquals(2, historyCalls.get());

      status.set(200); response.set(first);
      AtomicInteger boundedPages = new AtomicInteger();
      AtomicReference<String> limitMessage = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> panel.get().historyDialog = new JaineChatPanel.HistoryDialog() {
        public Object choosePage(JPanel p, String message, Object[] options) {
          int number = boundedPages.incrementAndGet();
          if (number == 50) {
            limitMessage.set(message);
            assertEquals(101, options.length);
            assertSame(JaineChatPanel.ManualSession.INSTANCE, options[100]);
            return null;
          }
          assertEquals(102, options.length);
          ArrayList<String> next = new ArrayList<>();
          for (int i = number * 100 + 1; i <= (number + 1) * 100; i++) next.add("\"" + id(i) + "\"");
          response.set(page(String.join(",", next), id((number + 1) * 100)));
          return options[100];
        }
        public String choose(JPanel p, String current) { fail("unexpected manual entry"); return null; }
        public void show(JPanel p, String text) { fail("unexpected history"); }
        public void close() {}
      });
      click(panel.get()); ready(panel.get());
      assertEquals(50, boundedPages.get());
      assertTrue(limitMessage.get().contains("5 000"));
    } finally {
      if (panel.get() != null) SwingUtilities.invokeAndWait(panel.get()::dispose);
      server.stop(0);
      restore("jaine.agent.baseUrl", oldUrl); restore("jaine.agent.token", oldToken);
    }
  }

  @Test void latePagesAndOpenChoiceDialogsAreInvalidated() throws Exception {
    AtomicReference<MTRepository> active = new AtomicReference<>(repo(REPO));
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[] {MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> active.get();
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
          case "removeRepositoryStateListener" -> null;
          default -> throw new UnsupportedOperationException(m.getName());
        });
    AtomicReference<CountDownLatch> started = new AtomicReference<>(), release = new AtomicReference<>();
    var executor = Executors.newCachedThreadPool();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.setExecutor(executor);
    server.createContext("/", e -> {
      try {
        if (e.getRequestURI().getPath().equals("/v1/session/repository-sessions") && started.get() != null) {
          started.get().countDown(); release.get().await(5, TimeUnit.SECONDS);
        }
        byte[] bytes = (e.getRequestURI().getPath().equals("/health") ? "{}"
            : page("\"" + id(1) + "\"", null)).getBytes(StandardCharsets.UTF_8);
        e.sendResponseHeaders(200, bytes.length); e.getResponseBody().write(bytes); e.close();
      } catch (Exception ex) { e.close(); }
    });
    server.start();
    String oldUrl = System.getProperty("jaine.agent.baseUrl"), oldToken = System.getProperty("jaine.agent.token");
    String url = "http://127.0.0.1:" + server.getAddress().getPort();
    System.setProperty("jaine.agent.baseUrl", url); System.setProperty("jaine.agent.token", "synthetic");
    AtomicReference<JaineChatPanel> panel = new AtomicReference<>();
    AtomicInteger choices = new AtomicInteger();
    try {
      SwingUtilities.invokeAndWait(() -> {
        panel.set(new JaineChatPanel(store, (p, m, i) -> null));
        panel.get().historyDialog = new JaineChatPanel.HistoryDialog() {
          public Object choosePage(JPanel p, String message, Object[] options) { choices.incrementAndGet(); return null; }
          public String choose(JPanel p, String current) { return null; }
          public void show(JPanel p, String text) { fail("stale display"); }
          public void close() {}
        };
      });
      for (int change = 0; change < 5; change++) {
        started.set(new CountDownLatch(1)); release.set(new CountDownLatch(1));
        click(panel.get()); assertTrue(started.get().await(5, TimeUnit.SECONDS));
        switch (change) {
          case 0 -> { active.set(repo("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb")); listener.get().repositoryOpened(active.get(), null); }
          case 1 -> listener.get().workspaceOpened(null);
          case 2 -> active.set(repo("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"));
          case 3 -> System.setProperty("jaine.agent.token", "changed");
          default -> System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:1");
        }
        release.get().countDown(); ready(panel.get());
        assertEquals(0, choices.get());
        active.set(repo(REPO)); listener.get().repositoryOpened(active.get(), null);
        System.setProperty("jaine.agent.token", "synthetic"); System.setProperty("jaine.agent.baseUrl", url);
      }
      started.set(null);
      for (int change = 0; change < 6; change++) {
        CountDownLatch opened = new CountDownLatch(1), closed = new CountDownLatch(1);
        boolean manual = change == 5;
        SwingUtilities.invokeAndWait(() -> panel.get().historyDialog = new JaineChatPanel.HistoryDialog() {
          SecondaryLoop loop;
          private void block() {
            loop = Toolkit.getDefaultToolkit().getSystemEventQueue().createSecondaryLoop();
            opened.countDown(); assertTrue(loop.enter());
          }
          public Object choosePage(JPanel p, String message, Object[] options) {
            if (manual) return JaineChatPanel.ManualSession.INSTANCE;
            block(); return options[0];
          }
          public String choose(JPanel p, String current) { block(); return id(1); }
          public void show(JPanel p, String text) { fail("stale selection"); }
          public void close() { if (loop != null) { loop.exit(); closed.countDown(); } }
        });
        click(panel.get()); assertTrue(opened.await(5, TimeUnit.SECONDS));
        switch (change) {
          case 0 -> { active.set(repo("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb")); listener.get().repositoryOpened(active.get(), null); }
          case 1 -> listener.get().workspaceOpened(null);
          case 2 -> active.set(repo("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"));
          case 3 -> System.setProperty("jaine.agent.token", "changed");
          case 4 -> System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:1");
          default -> panel.get().dispose();
        }
        assertTrue(closed.await(5, TimeUnit.SECONDS));
        if (change != 5) {
          ready(panel.get());
          active.set(repo(REPO)); listener.get().repositoryOpened(active.get(), null);
          System.setProperty("jaine.agent.token", "synthetic"); System.setProperty("jaine.agent.baseUrl", url);
        }
      }
      started.set(new CountDownLatch(1)); release.set(new CountDownLatch(1));
      SwingUtilities.invokeAndWait(() -> {
        panel.set(new JaineChatPanel(store, (p, m, i) -> null));
        panel.get().historyDialog = new JaineChatPanel.HistoryDialog() {
          public Object choosePage(JPanel p, String message, Object[] options) { choices.incrementAndGet(); return null; }
          public String choose(JPanel p, String current) { return null; }
          public void show(JPanel p, String text) { fail("disposed display"); }
          public void close() {}
        };
      });
      click(panel.get()); assertTrue(started.get().await(5, TimeUnit.SECONDS));
      panel.get().dispose(); release.get().countDown();
      SwingUtilities.invokeAndWait(() -> {});
      assertEquals(0, choices.get());
    } finally {
      if (release.get() != null) release.get().countDown();
      server.stop(0); executor.shutdownNow();
      restore("jaine.agent.baseUrl", oldUrl); restore("jaine.agent.token", oldToken);
    }
  }
}
