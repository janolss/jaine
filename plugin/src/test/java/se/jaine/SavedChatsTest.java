package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.atomic.AtomicReference;
import javax.swing.JButton;
import javax.swing.JTextArea;
import javax.swing.SwingUtilities;
import org.junit.jupiter.api.Test;
import se.conciliate.extensions.store.MTRepository;
import se.conciliate.extensions.store.MTStore;

import static org.junit.jupiter.api.Assertions.*;

final class SavedChatsTest {
  private static final String REPO = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String TOKEN = "synthetic";

  private static Object field(Object o, String name) throws Exception {
    Field f = o.getClass().getDeclaredField(name); f.setAccessible(true); return f.get(o);
  }
  private static MTRepository repo() {
    return (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[] {MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> REPO;
          case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
  }
  private static String text(JaineChatPanel panel) throws Exception {
    AtomicReference<String> value = new AtomicReference<>();
    SwingUtilities.invokeAndWait(() -> {
      try { value.set(((JTextArea) field(panel, "history")).getText()); }
      catch (Exception e) { throw new RuntimeException(e); }
    });
    return value.get();
  }
  private static void restore(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }

  private static final String CHAT = "{\"id\":\"chat-1\",\"title\":\"Visa roller\",\"provider\":\"local\","
      + "\"model\":\"m\",\"updated\":200,\"turns\":2}";
  private static final String OLDER = "{\"id\":\"chat-0\",\"title\":\"Äldre\",\"provider\":\"local\","
      + "\"model\":\"m\",\"updated\":100,\"turns\":1}";

  @Test void settingsAndSavedChatsAreReadAndCheckedStrictly() throws Exception {
    AtomicReference<String> chats = new AtomicReference<>("{\"saving\":true,\"chats\":[" + OLDER + "," + CHAT + "]}");
    AtomicReference<String> opened = new AtomicReference<>();
    AtomicReference<String> openBody = new AtomicReference<>();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/", e -> {
      String path = e.getRequestURI().getPath(), body;
      if (!("Bearer " + TOKEN).equals(e.getRequestHeaders().getFirst("Authorization"))) {
        e.sendResponseHeaders(401, -1); e.close(); return;
      }
      switch (path) {
        case "/v1/settings" -> body = "{\"twoC8\":{\"baseUrl\":\"https://example.test\",\"connected\":true,"
            + "\"state\":\"running\",\"hasKey\":true,\"allowWrites\":false,\"saved\":true},"
            + "\"providers\":[{\"id\":\"local\",\"enabled\":true,\"requiresLogin\":false,\"login\":\"not_started\"},"
            + "{\"id\":\"copilot-2c8-grounded\",\"enabled\":true,\"requiresLogin\":true,\"login\":\"ready\"}],"
            + "\"savedChats\":{\"enabled\":true}}";
        case "/v1/chats" -> body = chats.get();
        case "/v1/chats/chat-1/open" -> {
          openBody.set(new String(e.getRequestBody().readAllBytes(), StandardCharsets.UTF_8));
          body = opened.get();
        }
        default -> { e.sendResponseHeaders(404, -1); e.close(); return; }
      }
      byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
      e.sendResponseHeaders(200, bytes.length); e.getResponseBody().write(bytes); e.close();
    });
    server.start();
    String oldUrl = System.getProperty("jaine.agent.baseUrl"), oldToken = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    try {
      AgentClient client = new AgentClient();
      AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
      AgentClient.AgentSettings settings = client.settings(target);
      assertTrue(settings.twoC8Connected());
      assertEquals("https://example.test", settings.twoC8Address());
      assertEquals("ready", settings.providers().get(1).login());
      assertTrue(settings.providers().get(1).requiresLogin());

      var list = client.savedChats(target, REPO);
      assertEquals("chat-1", list.get(0).id(), "newest first");
      assertEquals(2, list.size());
      assertThrows(IllegalArgumentException.class, () -> client.savedChats(target, "not-a-uuid"));
      for (String invalid : new String[] {
          "{\"chats\":[" + CHAT + "," + CHAT + "]}",
          "{\"chats\":[{\"id\":\"x\",\"title\":\"t\",\"provider\":\"p\",\"model\":\"m\",\"updated\":1}]}",
          "{\"chats\":\"no\"}"}) {
        chats.set(invalid);
        assertThrows(java.io.IOException.class, () -> client.savedChats(target, REPO));
      }

      AgentClient.SavedChat chat = new AgentClient.SavedChat("chat-1", "Visa roller", "local", "m", 200, 2);
      opened.set("{\"sessionId\":\"s2\",\"provider\":\"local\",\"model\":\"m\",\"repositoryId\":\"" + REPO
          + "\",\"chatId\":\"chat-1\",\"saving\":true,\"turns\":[{\"role\":\"User\",\"content\":\"Fråga\"},"
          + "{\"role\":\"Assistant\",\"content\":\"Svar\"}]}");
      AgentClient.OpenedChat result = client.openSavedChat(target, REPO, chat);
      assertEquals("{\"model\":\"m\"}", openBody.get());
      assertEquals("s2", result.sessionId());
      assertEquals("user", result.turns().get(0).role());
      assertEquals("assistant", result.turns().get(1).role());
      assertFalse(result.toString().contains("Svar"));
      for (String wrong : new String[] {
          opened.get().replace("\"provider\":\"local\"", "\"provider\":\"other\""),
          opened.get().replace(REPO, "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"),
          opened.get().replace("\"User\"", "\"System\"")}) {
        opened.set(wrong);
        assertThrows(java.io.IOException.class, () -> client.openSavedChat(target, REPO, chat));
      }
    } finally {
      restore("jaine.agent.baseUrl", oldUrl); restore("jaine.agent.token", oldToken);
      server.stop(0);
    }
  }

  @Test void aSavedChatIsChosenAndContinuedInANewSession() throws Exception {
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/", e -> {
      String path = e.getRequestURI().getPath(), body;
      switch (path) {
        case "/health" -> body = "{\"ok\":true}";
        case "/v1/chats" -> body = "{\"saving\":true,\"chats\":[" + CHAT + "]}";
        case "/v1/chats/chat-1/open" -> body = "{\"sessionId\":\"s2\",\"provider\":\"local\",\"model\":\"m\","
            + "\"repositoryId\":\"" + REPO + "\",\"chatId\":\"chat-1\",\"saving\":true,\"turns\":["
            + "{\"role\":\"User\",\"content\":\"Vilka roller?\"},{\"role\":\"Assistant\",\"content\":\"Nio\"}]}";
        default -> { e.sendResponseHeaders(404, -1); e.close(); return; }
      }
      byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
      e.sendResponseHeaders(200, bytes.length); e.getResponseBody().write(bytes); e.close();
    });
    server.start();
    String oldUrl = System.getProperty("jaine.agent.baseUrl"), oldToken = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    try {
      MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
          new Class<?>[] {MTStore.class}, (p, m, a) -> switch (m.getName()) {
            case "getCurrentRepository" -> repo();
            case "addRepositoryStateListener", "removeRepositoryStateListener" -> null;
            default -> throw new UnsupportedOperationException(m.getName());
          });
      AtomicReference<Object[]> offered = new AtomicReference<>();
      AtomicReference<JaineChatPanel> panel = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> panel.set(new JaineChatPanel(store, (p, items, initial) -> {
        offered.set(items); return items[0];
      })));
      for (int i = 0; i < 250 && !((JButton) field(panel.get(), "browseSavedChats")).isEnabled(); i++)
        Thread.sleep(20);
      SwingUtilities.invokeAndWait(() -> {
        try { ((JButton) field(panel.get(), "browseSavedChats")).doClick(); }
        catch (Exception e) { throw new RuntimeException(e); }
      });
      String shown = "";
      for (int i = 0; i < 250 && !shown.contains("Nio"); i++) { Thread.sleep(20); shown = text(panel.get()); }
      assertEquals(1, offered.get().length);
      assertTrue(shown.contains("Sparad chatt öppnad"), shown);
      assertTrue(shown.contains("Du: Vilka roller?"), shown);
      assertTrue(shown.contains("JAIne:\nNio"), shown);
      assertEquals("s2", field(panel.get(), "sessionId"));
      assertEquals("local", field(panel.get(), "sessionProvider"));
      assertEquals(REPO, field(panel.get(), "sessionRepositoryId"));
    } finally {
      restore("jaine.agent.baseUrl", oldUrl); restore("jaine.agent.token", oldToken);
      server.stop(0);
    }
  }
}
