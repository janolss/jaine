package se.jaine;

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
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;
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

final class ArtifactPanelTest {
  private static final String PROJECT = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String TOKEN = "synthetic-token";
  private static final String REV = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

  private static Object field(Object o, String name) throws Exception {
    Field f = o.getClass().getDeclaredField(name); f.setAccessible(true); return f.get(o);
  }
  private static void click(JaineChatPanel panel, String name) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JButton) field(panel, name)).doClick(); }
      catch (Exception e) { throw new RuntimeException(e); }
    });
  }
  private static void awaitText(JaineChatPanel panel, String text) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<String> result = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try { result.set(((JTextArea) field(panel, "history")).getText()); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      if (result.get().contains(text)) return;
      Thread.sleep(20);
    }
    fail("Missing UI text: " + text);
  }
  private static void ready(JaineChatPanel panel) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<Boolean> enabled = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try { enabled.set(((JButton) field(panel, "browseArtifacts")).isEnabled()); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      if (enabled.get()) return;
      Thread.sleep(20);
    }
    fail("UI remained busy");
  }
  private static void restore(String key, String old) {
    if (old == null) System.clearProperty(key); else System.setProperty(key, old);
  }

  @Test void browsePagesAndDiscardStaleContext() throws Exception {
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTRepository repo = (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[]{MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> PROJECT; case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[]{MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> repo;
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
          case "removeRepositoryStateListener" -> { listener.set(null); yield null; }
          default -> throw new UnsupportedOperationException(m.getName());
        });
    List<String> revisions = new ArrayList<>();
    for (int i = 0; i < 50; i++) revisions.add(String.format("00000000-0000-4000-8000-%012d", i));
    List<String> artifacts = new ArrayList<>();
    for (int i = 0; i < 50; i++)
      artifacts.add("{\"name\":\"A" + String.format("%02d", i) + "\",\"revision\":\"" + REV + "\"}");
    AtomicInteger reads = new AtomicInteger(), choices = new AtomicInteger();
    AtomicInteger legacyStatus = new AtomicInteger(200);
    AtomicReference<AgentClient.Artifact> shown = new AtomicReference<>();
    AtomicReference<String> project = new AtomicReference<>(PROJECT);
    AtomicBoolean changeBinding = new AtomicBoolean();
    AtomicBoolean changeBetweenPages = new AtomicBoolean();
    AtomicBoolean legacy = new AtomicBoolean();
    AtomicBoolean legacyBroken = new AtomicBoolean();
    AtomicBoolean blockNext = new AtomicBoolean();
    AtomicReference<CountDownLatch> started = new AtomicReference<>(), release = new AtomicReference<>();
    var executor = Executors.newCachedThreadPool();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.setExecutor(executor);
    // The panel follows changes on its own; those requests are not part of what is counted here.
    server.createContext("/v1/changes", e -> { e.sendResponseHeaders(404, -1); e.close(); });
    server.createContext("/", e -> {
      try {
        String path = e.getRequestURI().getPath(), response;
        int status = 200;
        if (!path.equals("/health")) assertEquals("Bearer " + TOKEN, e.getRequestHeaders().getFirst("Authorization"));
        switch (path) {
          case "/health" -> response = "{\"ok\":true}";
          // The status line asks for the settings; this agent has none.
          case "/v1/settings" -> response = "{}";
          case "/v1/chat" -> response = "{\"sessionId\":\"s1\",\"reply\":\"ok\",\"toolsUsed\":[],\"error\":null}";
          case "/v1/session/model" -> response = "{\"sessionId\":\"s1\",\"provider\":null,\"model\":null}";
          case "/v1/session/project" -> response = "{\"sessionId\":\"s1\",\"projectId\":"
              + (project.get() == null ? "null" : "\"" + project.get() + "\"") + "}";
          default -> {
            assertEquals("GET", e.getRequestMethod());
            if (path.endsWith("/artifact-pages")) {
              boolean next = e.getRequestURI().getRawQuery().contains("after=");
              if (started.get() != null && (!blockNext.get() || next)) {
                started.get().countDown(); assertTrue(release.get().await(5, TimeUnit.SECONDS));
              }
              response = next
                  ? "{\"artifacts\":[{\"name\":\"STATE.md\",\"revision\":\"" + revisions.get(0) + "\"}],\"next_cursor\":null}"
                  : "{\"artifacts\":[" + String.join(",", artifacts) + "],\"next_cursor\":\"A49\"}";
              if (legacy.get()) status = 404;
              if (!next && changeBetweenPages.get()) project.set(null);
            } else if (path.endsWith("/artifacts")) {
              if (legacyBroken.get()) {
                e.sendResponseHeaders(200, 100);
                e.getResponseBody().write("synthetic-private-error".getBytes(StandardCharsets.UTF_8));
                e.close(); return;
              }
              status = legacyStatus.get();
              response = "{\"artifacts\":[{\"name\":\"STATE.md\",\"revision\":\"" + revisions.get(0) + "\"}]}";
            } else if (path.endsWith("/revisions")) {
              response = e.getRequestURI().getRawQuery().contains("before=")
                  ? "{\"revisions\":[\"" + REV + "\"],\"next_cursor\":null}"
                  : "{\"revisions\":[\"" + String.join("\",\"", revisions) + "\"],\"next_cursor\":\""
                      + revisions.get(49) + "\"}";
              if (changeBinding.get()) project.set(null);
            } else {
              reads.incrementAndGet();
              response = "{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"name\":\"STATE.md\","
                  + "\"revision\":\"" + REV + "\",\"text\":\"private synthetic content\"}";
            }
          }
        }
        byte[] bytes = response.getBytes(StandardCharsets.UTF_8);
        e.sendResponseHeaders(status, bytes.length); e.getResponseBody().write(bytes); e.close();
      } catch (Exception ex) { e.close(); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    AtomicReference<JaineChatPanel> ref = new AtomicReference<>();
    try {
      SwingUtilities.invokeAndWait(() -> ref.set(new JaineChatPanel(store, (p, m, i) -> null,
          (p, m, o, i) -> null, (p, retry) -> null, p -> false, new JaineChatPanel.ArtifactDialog() {
            public Object choose(JPanel p, String message, Object[] options) {
              assertTrue(SwingUtilities.isEventDispatchThread());
              assertTrue(message.contains(PROJECT));
              return switch (choices.getAndIncrement()) {
                case 0, 2 -> options[options.length - 1];
                default -> options[0];
              };
            }
            public void show(JPanel p, AgentClient.Artifact value) { shown.set(value); }
            public void close() {}
          })));
      JaineChatPanel panel = ref.get();
      click(panel, "browseArtifacts"); awaitText(panel, "session med projektkoppling krävs");
      SwingUtilities.invokeAndWait(() -> {
        try { ((JTextField) field(panel, "input")).setText("start"); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      click(panel, "send"); awaitText(panel, "JAIne:"); ready(panel);
      click(panel, "browseArtifacts"); ready(panel);
      assertNotNull(shown.get()); assertEquals(REV, shown.get().revision());
      assertEquals("private synthetic content", shown.get().text());
      assertEquals(4, choices.get()); assertEquals(1, reads.get());
      assertFalse(((JTextArea) field(panel, "history")).getText().contains("private synthetic content"));
      legacy.set(true); choices.set(1);
      click(panel, "browseArtifacts"); awaitText(panel, "Äldre agent: artefaktlistan"); ready(panel);
      assertEquals(2, reads.get()); assertEquals(REV, shown.get().revision());
      int previousChoices = choices.get();
      legacyStatus.set(404);
      click(panel, "browseArtifacts"); awaitText(panel, "Kunde inte läsa projektartefakter (HTTP 404)"); ready(panel);
      assertEquals(previousChoices, choices.get()); assertEquals(2, reads.get());
      legacyStatus.set(200);
      legacyBroken.set(true);
      click(panel, "browseArtifacts"); awaitText(panel, "Anslutningen till agenten misslyckades"); ready(panel);
      assertFalse(((JTextArea) field(panel, "history")).getText().contains("synthetic-private-error"));
      assertEquals(previousChoices, choices.get()); assertEquals(2, reads.get());
      legacyBroken.set(false);
      legacy.set(false);
      choices.set(0);
      changeBetweenPages.set(true);
      click(panel, "browseArtifacts"); awaitText(panel, "Kunde inte läsa projektartefakter"); ready(panel);
      assertEquals(1, choices.get()); assertEquals(2, reads.get());
      changeBetweenPages.set(false); project.set(PROJECT);
      changeBinding.set(true);
      click(panel, "browseArtifacts"); awaitText(panel, "Kunde inte läsa projektartefakter"); ready(panel);
      assertEquals(2, reads.get());
      changeBinding.set(false);
      project.set(null); click(panel, "browseArtifacts"); awaitText(panel, "ingen projektkoppling"); ready(panel);
      project.set(PROJECT);
      choices.set(0);
      blockNext.set(true);
      started.set(new CountDownLatch(1)); release.set(new CountDownLatch(1));
      click(panel, "browseArtifacts"); assertTrue(started.get().await(5, TimeUnit.SECONDS));
      SwingUtilities.invokeAndWait(() -> listener.get().workspaceOpened(null));
      release.get().countDown(); ready(panel);
      assertEquals(1, choices.get()); assertEquals(2, reads.get());
    } finally {
      if (release.get() != null) release.get().countDown();
      if (ref.get() != null) SwingUtilities.invokeAndWait(ref.get()::dispose);
      server.stop(0); executor.shutdownNow();
      restore("jaine.agent.baseUrl", url); restore("jaine.agent.token", token);
    }
  }
}
