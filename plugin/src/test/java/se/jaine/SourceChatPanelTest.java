package se.jaine;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.sun.net.httpserver.HttpServer;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import javax.swing.JButton;
import javax.swing.JLabel;
import javax.swing.JPanel;
import javax.swing.JTextArea;
import javax.swing.JTextField;
import javax.swing.SwingUtilities;
import org.junit.jupiter.api.Test;
import se.conciliate.extensions.store.MTRepository;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.store.event.MTRepositoryStateListener;

import static org.junit.jupiter.api.Assertions.*;

final class SourceChatPanelTest {
  private static final String PROJECT = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String SOURCE = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  private static final String TOKEN = "synthetic-token";
  private static final ObjectMapper JSON = new ObjectMapper();

  private static Object field(Object o, String name) throws Exception {
    Field field = o.getClass().getDeclaredField(name);
    field.setAccessible(true);
    return field.get(o);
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
        result.set(value instanceof JLabel label ? label.getText() : ((JTextArea) value).getText());
      } catch (Exception ex) { throw new RuntimeException(ex); }
    });
    return result.get();
  }

  private static void awaitText(JaineChatPanel panel, String field, String expected) throws Exception {
    for (int i = 0; i < 250; i++) {
      if (text(panel, field).contains(expected)) return;
      Thread.sleep(20);
    }
    fail("Missing " + expected);
  }

  private static void ready(JaineChatPanel panel) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicBoolean enabled = new AtomicBoolean();
      SwingUtilities.invokeAndWait(() -> {
        try { enabled.set(((JButton) field(panel, "selectChatSource")).isEnabled()); }
        catch (Exception ex) { throw new RuntimeException(ex); }
      });
      if (enabled.get()) return;
      Thread.sleep(20);
    }
    fail("Panel remained busy");
  }

  private static void send(JaineChatPanel panel, String message) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JTextField) field(panel, "input")).setText(message); }
      catch (Exception ex) { throw new RuntimeException(ex); }
    });
    click(panel, "send");
  }

  private static void restore(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }

  @Test void selectedSourceIsExplicitOneTurnAndFailsClosed() throws Exception {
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
    List<JsonNode> chats = Collections.synchronizedList(new ArrayList<>());
    AtomicBoolean supported = new AtomicBoolean(true);
    AtomicBoolean confirm = new AtomicBoolean(false);
    AtomicReference<String> binding = new AtomicReference<>(PROJECT);
    AtomicInteger chatStatus = new AtomicInteger(200);
    AtomicReference<String> chatResponse = new AtomicReference<>();
    AtomicReference<String> warning = new AtomicReference<>("");
    AtomicReference<CountDownLatch> entered = new AtomicReference<>();
    AtomicReference<CountDownLatch> release = new AtomicReference<>();
    AtomicReference<CountDownLatch> capEntered = new AtomicReference<>();
    AtomicReference<CountDownLatch> capRelease = new AtomicReference<>();
    AtomicReference<JaineChatPanel> panelRef = new AtomicReference<>();
    var executor = Executors.newCachedThreadPool();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.setExecutor(executor);
    server.createContext("/", exchange -> {
      try {
        String path = exchange.getRequestURI().getPath();
        String response;
        int status = 200;
        switch (path) {
          case "/health" -> response = "{\"ok\":true}";
          case "/v1/session/model" -> response = "{\"sessionId\":\"s1\",\"provider\":null,\"model\":null}";
          case "/v1/session/project" -> response = "{\"sessionId\":\"s1\",\"projectId\":"
              + (binding.get() == null ? "null" : "\"" + binding.get() + "\"") + "}";
          case "/v1/projects/" + PROJECT + "/sources" ->
              response = "{\"sources\":[\"" + SOURCE + "\"],\"next_cursor\":null}";
          case "/v1/capabilities" -> {
            CountDownLatch wait = capEntered.getAndSet(null);
            if (wait != null) {
              wait.countDown();
              capRelease.get().await(5, TimeUnit.SECONDS);
            }
            response = supported.get() ? "{\"version\":1,\"selectedProjectSourceChat\":true}"
                : "{\"version\":1}";
          }
          case "/v1/chat" -> {
            chats.add(JSON.readTree(exchange.getRequestBody()));
            CountDownLatch wait = entered.getAndSet(null);
            if (wait != null) {
              wait.countDown();
              release.get().await(5, TimeUnit.SECONDS);
            }
            status = chatStatus.get();
            response = chatResponse.get() != null ? chatResponse.get() : status == 200
                ? "{\"sessionId\":\"s1\",\"reply\":\"synthetic answer\",\"toolsUsed\":[],\"error\":null}"
                : "{\"sessionId\":\"s1\",\"reply\":\"\",\"toolsUsed\":[],\"error\":\"" + TOKEN + "\"}";
          }
          // The status line asks for the settings; this agent has none.
          case "/v1/settings" -> response = "{}";
          default -> throw new AssertionError("Unexpected path " + path);
        }
        byte[] bytes = response.getBytes(StandardCharsets.UTF_8);
        exchange.sendResponseHeaders(status, bytes.length);
        exchange.getResponseBody().write(bytes);
        exchange.close();
      } catch (Exception ex) { exchange.close(); }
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
              if (options[0] instanceof AgentClient.SourceSummary) return options[0];
              warning.set(message);
              return confirm.get() ? options[1] : options[0];
            }
            public void show(JPanel p, AgentClient.Source source) { fail("Source must not be read"); }
            public void close() {}
          })));
      JaineChatPanel panel = panelRef.get();
      send(panel, "first");
      awaitText(panel, "history", "synthetic answer");
      awaitText(panel, "projectLabel", PROJECT);
      ready(panel);
      assertFalse(chats.get(0).has("projectSource"));

      click(panel, "selectChatSource");
      ready(panel);
      assertTrue(text(panel, "sourceLabel").contains("ingen"));
      assertTrue(warning.get().contains("utan verktyg"));
      assertTrue(warning.get().contains("16 KiB"));
      assertTrue(warning.get().contains("senare verktygsförfrågningar"));
      assertTrue(warning.get().contains("GitHub Copilot"));

      confirm.set(true);
      SwingUtilities.invokeAndWait(() -> {
        try {
          Field provider = panel.getClass().getDeclaredField("sessionProvider");
          provider.setAccessible(true);
          provider.set(panel, "copilot-2c8-grounded");
        } catch (Exception ex) { throw new RuntimeException(ex); }
      });
      click(panel, "selectChatSource");
      awaitText(panel, "sourceLabel", SOURCE);
      ready(panel);
      send(panel, "selected");
      awaitText(panel, "history", "Du: selected");
      ready(panel);
      assertEquals(PROJECT, chats.get(1).path("projectSource").path("projectId").asText());
      assertEquals(SOURCE, chats.get(1).path("projectSource").path("sourceId").asText());
      assertEquals("copilot-2c8-grounded", chats.get(1).path("expectedProvider").asText());
      assertTrue(text(panel, "sourceLabel").contains("ingen"));
      send(panel, "ordinary");
      ready(panel);
      assertFalse(chats.get(2).has("projectSource"));

      click(panel, "selectChatSource");
      awaitText(panel, "sourceLabel", SOURCE);
      ready(panel);
      supported.set(false);
      send(panel, "unsupported");
      awaitText(panel, "history", "stöder inte meddelanden med källa");
      ready(panel);
      assertEquals(3, chats.size());
      supported.set(true);

      click(panel, "selectChatSource");
      awaitText(panel, "sourceLabel", SOURCE);
      ready(panel);
      binding.set(null);
      send(panel, "changed binding");
      awaitText(panel, "history", "Projektkopplingen har ändrats");
      ready(panel);
      assertEquals(3, chats.size());
      binding.set(PROJECT);

      click(panel, "selectChatSource");
      awaitText(panel, "sourceLabel", SOURCE);
      ready(panel);
      chatStatus.set(400);
      send(panel, "rejected");
      awaitText(panel, "history", "Meddelandet med källa avvisades");
      ready(panel);
      assertFalse(text(panel, "history").contains(TOKEN));
      assertTrue(text(panel, "sourceLabel").contains("ingen"));
      chatStatus.set(200);

      send(panel, "after failure");
      ready(panel);
      assertFalse(chats.get(chats.size() - 1).has("projectSource"));

      for (String invalid : List.of(
          "{\"sessionId\":\"other\",\"reply\":\"not trusted\",\"toolsUsed\":[],\"error\":null}",
          "{\"sessionId\":\"s1\",\"reply\":\"not trusted\",\"toolsUsed\":[\"search\"],\"error\":null}",
          "{\"sessionId\":\"s1\",\"reply\":\"not trusted\",\"error\":null}",
          "{\"sessionId\":\"s1\",\"reply\":\"not trusted\",\"toolsUsed\":[],\"error\":null,\"error\":null}")) {
        click(panel, "selectChatSource");
        awaitText(panel, "sourceLabel", SOURCE);
        ready(panel);
        chatResponse.set(invalid);
        send(panel, "bad response");
        ready(panel);
        assertFalse(text(panel, "history").contains("not trusted"));
        assertTrue(text(panel, "sourceLabel").contains("ingen"));
      }
      chatResponse.set(null);

      click(panel, "selectChatSource");
      awaitText(panel, "sourceLabel", SOURCE);
      ready(panel);
      int beforeChange = chats.size();
      System.setProperty("jaine.agent.token", "another-synthetic-token");
      send(panel, "changed target");
      awaitText(panel, "history", "Källvalets kontext har ändrats");
      assertEquals(beforeChange, chats.size());
      assertTrue(text(panel, "sourceLabel").contains("ingen"));
      System.setProperty("jaine.agent.token", TOKEN);

      click(panel, "selectChatSource");
      awaitText(panel, "sourceLabel", SOURCE);
      ready(panel);
      CountDownLatch capArrived = new CountDownLatch(1), capDone = new CountDownLatch(1);
      capEntered.set(capArrived);
      capRelease.set(capDone);
      beforeChange = chats.size();
      send(panel, "context changes before dispatch");
      assertTrue(capArrived.await(5, TimeUnit.SECONDS));
      SwingUtilities.invokeAndWait(() -> listener.get().workspaceOpened(null));
      capDone.countDown();
      ready(panel);
      assertEquals(beforeChange, chats.size());
      assertTrue(text(panel, "sourceLabel").contains("ingen"));

      send(panel, "new session");
      awaitText(panel, "history", "synthetic answer");
      awaitText(panel, "projectLabel", PROJECT);
      ready(panel);
      click(panel, "selectChatSource");
      awaitText(panel, "sourceLabel", SOURCE);
      ready(panel);
      CountDownLatch arrived = new CountDownLatch(1), done = new CountDownLatch(1);
      entered.set(arrived);
      release.set(done);
      send(panel, "late");
      assertTrue(arrived.await(5, TimeUnit.SECONDS));
      SwingUtilities.invokeAndWait(() -> listener.get().workspaceOpened(null));
      done.countDown();
      ready(panel);
      assertFalse(text(panel, "history").contains("synthetic answer"));
      assertTrue(text(panel, "sourceLabel").contains("ingen"));
    } finally {
      if (release.get() != null) release.get().countDown();
      if (capRelease.get() != null) capRelease.get().countDown();
      if (panelRef.get() != null) SwingUtilities.invokeAndWait(panelRef.get()::dispose);
      server.stop(0);
      executor.shutdownNow();
      restore("jaine.agent.baseUrl", url);
      restore("jaine.agent.token", token);
    }
  }
}
