package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.List;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import java.util.concurrent.atomic.AtomicBoolean;
import javax.swing.JButton;
import javax.swing.JPanel;
import javax.swing.JTextArea;
import javax.swing.JTextField;
import javax.swing.SwingUtilities;
import org.junit.jupiter.api.Test;
import se.conciliate.extensions.store.MTRepository;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.store.event.MTRepositoryStateListener;

import static org.junit.jupiter.api.Assertions.*;

final class SourcePanelTest {
  private static final String PROJECT = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String SOURCE_ID = "00000000-0000-4000-8000-000000000100";
  private static final String TOKEN = "synthetic-source-token";
  private static final String TEXT = "synthetic UTF-8 source Å\n";

  private static String uuid(int value) {
    return String.format("00000000-0000-4000-8000-%012d", value);
  }

  private static String digest(String text) throws Exception {
    return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256")
        .digest(text.getBytes(StandardCharsets.UTF_8)));
  }

  private static Object field(Object o, String name) throws Exception {
    Field f = o.getClass().getDeclaredField(name);
    f.setAccessible(true);
    return f.get(o);
  }

  private static void click(JaineChatPanel panel, String name) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JButton) field(panel, name)).doClick(); }
      catch (Exception e) { throw new RuntimeException(e); }
    });
  }

  private static void awaitText(JaineChatPanel panel, String expected) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<String> result = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try { result.set(((JTextArea) field(panel, "history")).getText()); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      if (result.get().contains(expected)) return;
      Thread.sleep(20);
    }
    fail("Missing UI text: " + expected);
  }

  private static void ready(JaineChatPanel panel) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<Boolean> enabled = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try { enabled.set(((JButton) field(panel, "browseSources")).isEnabled()); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      if (enabled.get()) return;
      Thread.sleep(20);
    }
    fail("UI remained busy");
  }

  private static void send(JaineChatPanel panel) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JTextField) field(panel, "input")).setText("synthetic start"); }
      catch (Exception e) { throw new RuntimeException(e); }
    });
    click(panel, "send");
    awaitText(panel, "JAIne:");
    ready(panel);
  }

  private static void restore(String key, String old) {
    if (old == null) System.clearProperty(key); else System.setProperty(key, old);
  }

  @Test void browseSourcePagesAndClearOpenContentOnContextChangeAndDispose() throws Exception {
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTRepository repo = (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[]{MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> PROJECT;
          case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[]{MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> repo;
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
          case "removeRepositoryStateListener" -> { listener.set(null); yield null; }
          default -> throw new UnsupportedOperationException(m.getName());
        });
    List<String> first = new ArrayList<>();
    for (int i = 0; i < 100; i++) first.add("\"" + uuid(i) + "\"");
    AtomicInteger pageRequests = new AtomicInteger(), reads = new AtomicInteger(), closes = new AtomicInteger();
    AtomicBoolean changeBindingOnSelection = new AtomicBoolean();
    AtomicReference<String> binding = new AtomicReference<>(PROJECT);
    AtomicInteger listStatus = new AtomicInteger(200);
    AtomicInteger showAction = new AtomicInteger();
    AtomicReference<JaineChatPanel> panelRef = new AtomicReference<>();
    var executor = Executors.newCachedThreadPool();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.setExecutor(executor);
    server.createContext("/", e -> {
      try {
        String path = e.getRequestURI().getPath(), response;
        int status = 200;
        if (path.equals("/health")) {
          response = "{\"ok\":true}";
        } else {
          assertEquals("Bearer " + TOKEN, e.getRequestHeaders().getFirst("Authorization"));
          switch (path) {
            case "/v1/chat" -> response = "{\"sessionId\":\"s1\",\"reply\":\"ok\",\"toolsUsed\":[],\"error\":null}";
            case "/v1/session/model" -> response = "{\"sessionId\":\"s1\",\"provider\":null,\"model\":null}";
            case "/v1/session/project" -> response = "{\"sessionId\":\"s1\",\"projectId\":"
                + (binding.get() == null ? "null" : "\"" + binding.get() + "\"") + "}";
            case "/v1/projects/" + PROJECT + "/sources" -> {
              assertEquals("GET", e.getRequestMethod());
              assertEquals("no-store", e.getRequestHeaders().getFirst("Cache-Control"));
              pageRequests.incrementAndGet();
              status = listStatus.get();
              if (status == 404) response = "{\"error\":\"" + TOKEN + "\"}";
              else if (e.getRequestURI().getRawQuery().contains("after="))
                response = "{\"sources\":[\"" + SOURCE_ID + "\"],\"next_cursor\":null}";
              else response = "{\"sources\":[" + String.join(",", first)
                  + "],\"next_cursor\":\"" + uuid(99) + "\"}";
            }
            case "/v1/projects/" + PROJECT + "/sources/" + SOURCE_ID -> {
              assertEquals("GET", e.getRequestMethod());
              assertEquals("no-store", e.getRequestHeaders().getFirst("Cache-Control"));
              reads.incrementAndGet();
              response = "{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"source_id\":\""
                  + SOURCE_ID + "\",\"sha256\":\"" + digest(TEXT) + "\",\"text\":\"synthetic UTF-8 source Å\\n\"}";
            }
            case "/v1/settings" -> response = "{}";
            default -> throw new AssertionError("Unexpected path: " + path);
          }
        }
        byte[] bytes = response.getBytes(StandardCharsets.UTF_8);
        e.sendResponseHeaders(status, bytes.length);
        e.getResponseBody().write(bytes);
        e.close();
      } catch (Exception ex) { e.close(); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    try {
      SwingUtilities.invokeAndWait(() -> panelRef.set(new JaineChatPanel(store, (p, m, i) -> null,
          (p, m, o, i) -> null, (p, retry) -> null, p -> false,
          new JaineChatPanel.ArtifactDialog() {
            public Object choose(JPanel p, String message, Object[] options) { return null; }
            public void show(JPanel p, AgentClient.Artifact artifact) {}
            public void close() {}
          }, new JaineChatPanel.SourceDialog() {
            public Object choose(JPanel p, String message, Object[] options) {
              assertTrue(message.contains(PROJECT));
              Object last = options[options.length - 1];
              if (last.toString().startsWith("Visa fler källor")) return last;
              if (changeBindingOnSelection.compareAndSet(true, false)) binding.set(null);
              return options[0];
            }
            public void show(JPanel p, AgentClient.Source source) {
              assertEquals(TEXT, source.text());
              int action = showAction.getAndSet(0);
              if (action == 1) listener.get().workspaceOpened(null);
              if (action == 2) panelRef.get().dispose();
            }
            public void close() { closes.incrementAndGet(); }
          })));
      JaineChatPanel panel = panelRef.get();
      click(panel, "browseSources");
      awaitText(panel, "verifierad projektkoppling krävs");
      ready(panel);
      assertEquals(0, pageRequests.get());

      send(panel);
      listStatus.set(404);
      click(panel, "browseSources");
      awaitText(panel, "Äldre agenter stöder inte källbläddring");
      ready(panel);
      assertEquals(1, pageRequests.get());
      assertEquals(0, reads.get());
      assertFalse(((JTextArea) field(panel, "history")).getText().contains(TOKEN));
      listStatus.set(200);

      changeBindingOnSelection.set(true);
      click(panel, "browseSources");
      ready(panel);
      assertEquals(3, pageRequests.get());
      assertEquals(0, reads.get());
      assertTrue(((JTextArea) field(panel, "history")).getText().contains("Kunde inte läsa projektkällor"));
      assertEquals(2, closes.get());
      binding.set(PROJECT);

      showAction.set(1);
      click(panel, "browseSources");
      ready(panel);
      assertEquals(5, pageRequests.get());
      assertEquals(1, reads.get());
      assertEquals(5, closes.get());
      assertFalse(((JTextArea) field(panel, "history")).getText().contains(TEXT));

      send(panel);
      showAction.set(2);
      click(panel, "browseSources");
      ready(panel);
      assertEquals(7, pageRequests.get());
      assertEquals(2, reads.get());
      assertEquals(8, closes.get());
      assertFalse(((JTextArea) field(panel, "history")).getText().contains(TEXT));
    } finally {
      if (panelRef.get() != null) SwingUtilities.invokeAndWait(panelRef.get()::dispose);
      server.stop(0);
      executor.shutdownNow();
      restore("jaine.agent.baseUrl", url);
      restore("jaine.agent.token", token);
    }
  }
}
