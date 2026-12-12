package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.awt.SecondaryLoop;
import java.awt.Toolkit;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.net.URLDecoder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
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

final class HistoryPagesTest {
  private static final String REPO = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String OTHER = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  private static final String GEN = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
  private static String cursor(int n) { return GEN + ":" + n; }
  private static String turns(int n) {
    return String.join(",", Collections.nCopies(n, "{\"role\":\"user\",\"content\":\"synthetic private\"}"));
  }
  private static String page(String session, String repo, int n, String cursor) {
    return "{\"sessionId\":\"" + session + "\",\"repositoryId\":\"" + repo
        + "\",\"turns\":[" + turns(n) + "],\"nextCursor\":"
        + (cursor == null ? "null" : "\"" + cursor + "\"") + "}";
  }
  private static MTRepository repo(String id) {
    return (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[] {MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> id;
          case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
  }
  private static Object field(Object o, String name) throws Exception {
    Field f = o.getClass().getDeclaredField(name); f.setAccessible(true); return f.get(o);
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

  private static final class Fixture implements AutoCloseable {
    final AtomicReference<String> body = new AtomicReference<>(page("session", REPO, 16, cursor(16)));
    final AtomicInteger status = new AtomicInteger(200), legacy = new AtomicInteger(), unsafe = new AtomicInteger(),
        pages = new AtomicInteger(), laterStatus = new AtomicInteger(200);
    final AtomicReference<String> mode = new AtomicReference<>("fixed");
    final AtomicReference<MTRepository> active = new AtomicReference<>(repo(REPO));
    final AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    final AtomicReference<CountDownLatch> started = new AtomicReference<>(), release = new AtomicReference<>();
    final java.util.concurrent.ExecutorService executor = Executors.newCachedThreadPool();
    final HttpServer server;
    final String oldUrl = System.getProperty("jaine.agent.baseUrl"), oldToken = System.getProperty("jaine.agent.token");
    JaineChatPanel panel;
    Fixture() throws Exception {
      server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
      server.setExecutor(executor);
      // The panel follows changes on its own; those requests are not part of what is counted here.
      server.createContext("/v1/changes", e -> { e.sendResponseHeaders(404, -1); e.close(); });
      server.createContext("/", e -> {
        try {
          String path = e.getRequestURI().getPath(), text = "{}";
          int code = 200;
          if (path.equals("/v1/session/repository-sessions")) code = 404;
          else if (path.equals("/v1/session/repository-history-pages")) {
            pages.incrementAndGet();
            assertEquals("Bearer synthetic", e.getRequestHeaders().getFirst("Authorization"));
            String query = URLDecoder.decode(e.getRequestURI().getRawQuery(), StandardCharsets.UTF_8);
            assertTrue(query.contains("sessionId=session&repositoryId=" + REPO));
            boolean later = query.contains("&after=");
            if (later && started.get() != null) {
              started.get().countDown(); release.get().await(5, TimeUnit.SECONDS);
            }
            if (mode.get().equals("fixed")) { code = status.get(); text = body.get(); }
            else if (mode.get().equals("legacy")) code = 404;
            else if (mode.get().equals("unavailable")) code = 503;
            else if (later && laterStatus.get() != 200) code = laterStatus.get();
            else if (mode.get().equals("limit")) {
              int offset = later ? Integer.parseInt(query.substring(query.lastIndexOf(':') + 1)) : 0;
              text = page("session", REPO, 16, cursor(offset + 16));
            } else text = later ? page("session", REPO, 1, null) : page("session", REPO, 16, cursor(16));
          } else if (path.equals("/v1/session/repository-history")) {
            legacy.incrementAndGet();
            text = "{\"sessionId\":\"session\",\"repositoryId\":\"" + REPO + "\",\"turns\":[" + turns(1) + "]}";
          } else if (!path.equals("/health")) { unsafe.incrementAndGet(); code = 404; }
          byte[] bytes = text.getBytes(StandardCharsets.UTF_8);
          e.sendResponseHeaders(code, bytes.length); e.getResponseBody().write(bytes); e.close();
        } catch (Exception ex) { e.close(); }
      });
      server.start();
      System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
      System.setProperty("jaine.agent.token", "synthetic");
    }
    void createPanel(JaineChatPanel.HistoryDialog dialog) throws Exception {
      MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
          new Class<?>[] {MTStore.class}, (p, m, a) -> switch (m.getName()) {
            case "getCurrentRepository" -> active.get();
            case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
            case "removeRepositoryStateListener" -> null;
            default -> throw new UnsupportedOperationException(m.getName());
          });
      SwingUtilities.invokeAndWait(() -> {
        panel = new JaineChatPanel(store, (p, m, i) -> null);
        panel.historyDialog = dialog;
      });
    }
    public void close() throws Exception {
      if (release.get() != null) release.get().countDown();
      if (panel != null) SwingUtilities.invokeAndWait(panel::dispose);
      server.stop(0); executor.shutdownNow();
      restore("jaine.agent.baseUrl", oldUrl); restore("jaine.agent.token", oldToken);
    }
  }

  @Test void validatesIdentityCursorsBoundsAndFailures() throws Exception {
    try (Fixture f = new Fixture()) {
      AgentClient client = new AgentClient();
      AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
      assertEquals(cursor(16), client.repositoryHistoryPage(target, "session", REPO, null).nextCursor());
      f.body.set(page("session", REPO, 1, null));
      assertEquals(1, client.repositoryHistoryPage(target, "session", REPO, cursor(16)).turns().size());
      for (String invalid : new String[] {
          page("other", REPO, 16, cursor(16)), page("session", OTHER, 16, cursor(16)),
          page("session", REPO, 17, null), page("session", REPO, 15, cursor(16)),
          page("session", REPO, 16, "bad"), page("session", REPO, 16, cursor(32)),
          page("session", REPO, 16, GEN + ":016"),
          page("session", REPO, 16, GEN.toUpperCase() + ":16"),
          "{\"sessionId\":\"session\",\"repositoryId\":\"" + REPO + "\",\"turns\":[]}",
          "{\"sessionId\":\"session\",\"repositoryId\":\"" + REPO + "\",\"turns\":[],\"nextCursor\":3}",
          "x".repeat(1024 * 1024 + 1) }) {
        f.body.set(invalid);
        assertThrows(java.io.IOException.class, () -> client.repositoryHistoryPage(target, "session", REPO, null));
      }
      f.body.set(page("session", REPO, 16, OTHER + ":32"));
      assertThrows(java.io.IOException.class, () -> client.repositoryHistoryPage(target, "session", REPO, cursor(16)));
      f.body.set(page("session", REPO, 16, cursor(16)));
      assertThrows(java.io.IOException.class, () -> client.repositoryHistoryPage(target, "session", REPO, cursor(16)));
      f.body.set(page("session", REPO, 0, null));
      assertThrows(java.io.IOException.class, () -> client.repositoryHistoryPage(target, "session", REPO, cursor(16)));
      for (String invalid : new String[] {"bad", GEN + ":0", GEN + ":016", GEN + ":1", cursor(256)}) {
        int before = f.pages.get();
        assertThrows(IllegalArgumentException.class, () -> client.repositoryHistoryPage(target, "session", REPO, invalid));
        assertEquals(before, f.pages.get());
      }
      f.status.set(400); f.body.set("synthetic secret from server");
      assertFalse(assertThrows(AgentClient.ApiException.class,
          () -> client.repositoryHistoryPage(target, "session", REPO, cursor(16))).getMessage().contains("secret"));
    }
  }

  @Test void explicitPagesLegacyFallbackErrorsAndLimit() throws Exception {
    try (Fixture f = new Fixture()) {
      ArrayList<String> shown = new ArrayList<>();
      AtomicReference<Boolean> requestNext = new AtomicReference<>(true);
      f.createPanel(new JaineChatPanel.HistoryDialog() {
        public String choose(JPanel p, String current) { return "session"; }
        public void show(JPanel p, String text) { shown.add(text); }
        public boolean showPage(JPanel p, String text, boolean hasNext) {
          shown.add(text); return hasNext && requestNext.get();
        }
        public void close() {}
      });
      f.mode.set("normal");
      requestNext.set(false); click(f.panel); ready(f.panel);
      assertEquals(1, f.pages.get()); assertEquals(1, shown.size());
      assertTrue(shown.get(0).contains("1–16"));
      requestNext.set(true); shown.clear(); click(f.panel); ready(f.panel);
      assertEquals(3, f.pages.get()); assertEquals(2, shown.size());
      assertTrue(shown.get(1).contains("17–17"));
      assertNull(field(f.panel, "sessionId"));
      assertFalse(((JTextArea) field(f.panel, "history")).getText().contains("synthetic private"));
      f.mode.set("legacy"); shown.clear(); click(f.panel); ready(f.panel);
      assertEquals(1, f.legacy.get()); assertTrue(shown.get(0).contains("Äldre historik-API"));
      f.mode.set("unavailable"); click(f.panel); ready(f.panel);
      assertEquals(1, f.legacy.get());
      f.mode.set("normal");
      for (int code : new int[] {400, 404}) {
        f.laterStatus.set(code); shown.clear(); click(f.panel); ready(f.panel);
        assertEquals(1, shown.size()); assertEquals(1, f.legacy.get());
        assertTrue(((JTextArea) field(f.panel, "history")).getText().contains("Starta en ny läsning"));
      }
      f.laterStatus.set(200); f.mode.set("limit"); shown.clear();
      int before = f.pages.get(); click(f.panel); ready(f.panel);
      assertEquals(16, f.pages.get() - before); assertEquals(16, shown.size());
      assertTrue(shown.get(15).contains("Visningsgränsen 256"));
      assertEquals(0, f.unsafe.get());
    }
  }

  @Test void staleLaterResponseAndModalNextSelectionAreDiscarded() throws Exception {
    try (Fixture f = new Fixture()) {
      AtomicInteger shown = new AtomicInteger();
      f.createPanel(new JaineChatPanel.HistoryDialog() {
        public String choose(JPanel p, String current) { return "session"; }
        public void show(JPanel p, String text) { shown.incrementAndGet(); }
        public boolean showPage(JPanel p, String text, boolean hasNext) { shown.incrementAndGet(); return true; }
        public void close() {}
      });
      f.mode.set("normal");
      String url = System.getProperty("jaine.agent.baseUrl");
      for (int change = 0; change < 5; change++) {
        f.started.set(new CountDownLatch(1)); f.release.set(new CountDownLatch(1));
        int before = shown.get();
        click(f.panel); assertTrue(f.started.get().await(5, TimeUnit.SECONDS));
        switch (change) {
          case 0 -> { f.active.set(repo(OTHER)); f.listener.get().repositoryOpened(f.active.get(), null); }
          case 1 -> f.listener.get().workspaceOpened(null);
          case 2 -> f.active.set(repo(OTHER));
          case 3 -> System.setProperty("jaine.agent.token", "changed");
          default -> System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:1");
        }
        f.release.get().countDown(); ready(f.panel);
        assertEquals(before + 1, shown.get(), "late page must not be shown");
        f.active.set(repo(REPO)); f.listener.get().repositoryOpened(f.active.get(), null);
        System.setProperty("jaine.agent.token", "synthetic");
        System.setProperty("jaine.agent.baseUrl", url);
      }
      f.started.set(null);
      CountDownLatch opened = new CountDownLatch(1), closed = new CountDownLatch(1);
      SwingUtilities.invokeAndWait(() -> f.panel.historyDialog = new JaineChatPanel.HistoryDialog() {
        SecondaryLoop loop;
        public String choose(JPanel p, String current) { return "session"; }
        public void show(JPanel p, String text) { fail("unexpected"); }
        public boolean showPage(JPanel p, String text, boolean hasNext) {
          loop = Toolkit.getDefaultToolkit().getSystemEventQueue().createSecondaryLoop();
          opened.countDown(); assertTrue(loop.enter()); return true;
        }
        public void close() { if (loop != null) { loop.exit(); closed.countDown(); } }
      });
      int before = f.pages.get(); click(f.panel); assertTrue(opened.await(5, TimeUnit.SECONDS));
      f.listener.get().workspaceOpened(null);
      assertTrue(closed.await(5, TimeUnit.SECONDS)); ready(f.panel);
      assertEquals(1, f.pages.get() - before, "stale next selection must not fetch");
    }
  }
}
