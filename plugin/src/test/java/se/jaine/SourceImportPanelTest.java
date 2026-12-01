package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.HexFormat;
import java.util.UUID;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import javax.swing.JButton;
import javax.swing.JFileChooser;
import javax.swing.JLabel;
import javax.swing.JPanel;
import javax.swing.JTextArea;
import javax.swing.JTextField;
import javax.swing.SwingUtilities;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import se.conciliate.extensions.store.MTRepository;
import se.conciliate.extensions.store.MTStore;
import se.conciliate.extensions.store.event.MTRepositoryStateListener;

import static org.junit.jupiter.api.Assertions.*;

final class SourceImportPanelTest {
  private static final String PROJECT = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  private static final String TOKEN = "synthetic-import-token";
  private static final String TEXT = "synthetic import source Å\n";
  private Path fixtures;
  private Path input;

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
      catch (Exception ex) { throw new RuntimeException(ex); }
    });
  }

  private static String text(JaineChatPanel panel, String fieldName) throws Exception {
    AtomicReference<String> result = new AtomicReference<>();
    SwingUtilities.invokeAndWait(() -> {
      try {
        Object value = field(panel, fieldName);
        result.set(value instanceof JLabel label ? label.getText()
            : value instanceof JButton button ? button.getText() : ((JTextArea) value).getText());
      } catch (Exception ex) { throw new RuntimeException(ex); }
    });
    return result.get();
  }

  private static void awaitText(JaineChatPanel panel, String fieldName, String expected) throws Exception {
    for (int i = 0; i < 250; i++) {
      if (text(panel, fieldName).contains(expected)) return;
      Thread.sleep(20);
    }
    fail(fieldName + " saknar " + expected);
  }

  private static void ready(JaineChatPanel panel) throws Exception {
    awaitEnabled(panel, "importSource");
  }

  private static void awaitEnabled(JaineChatPanel panel, String buttonName) throws Exception {
    for (int i = 0; i < 250; i++) {
      AtomicReference<Boolean> enabled = new AtomicReference<>();
      SwingUtilities.invokeAndWait(() -> {
        try { enabled.set(((JButton) field(panel, buttonName)).isEnabled()); }
        catch (Exception ex) { throw new RuntimeException(ex); }
      });
      if (enabled.get()) return;
      Thread.sleep(20);
    }
    fail(buttonName + " remained disabled");
  }

  private static void send(JaineChatPanel panel) throws Exception {
    SwingUtilities.invokeAndWait(() -> {
      try { ((JTextField) field(panel, "input")).setText("synthetic start"); }
      catch (Exception ex) { throw new RuntimeException(ex); }
    });
    click(panel, "send");
    awaitText(panel, "history", "JAIne:");
    awaitText(panel, "projectLabel", PROJECT);
    ready(panel);
  }

  private static void restore(String key, String old) {
    if (old == null) System.clearProperty(key); else System.setProperty(key, old);
  }

  @BeforeEach void createFixtureDirectory() throws Exception {
    Files.createDirectories(Path.of("target"));
    fixtures = Files.createDirectory(Path.of("target", "source-import-panel-" + UUID.randomUUID()));
    input = fixtures.resolve("panel.txt");
  }

  @AfterEach void cleanFixture() throws Exception {
    if (input != null) Files.deleteIfExists(input);
    if (fixtures != null) Files.deleteIfExists(fixtures);
  }

  @Test void standardChooserApproveAndCancelDismissModalFlow() {
    JFileChooser chooser = new JFileChooser();
    AtomicBoolean approved = new AtomicBoolean();
    AtomicBoolean modalVisible = new AtomicBoolean(true);
    JaineChatPanel.bindSourceChooserActions(chooser, approved::set, () -> modalVisible.set(false));

    chooser.setSelectedFile(input.toFile());
    chooser.approveSelection();
    assertTrue(approved.get());
    assertFalse(modalVisible.get());
    assertEquals(input.toFile(), chooser.getSelectedFile());

    modalVisible.set(true);
    chooser.cancelSelection();
    assertFalse(approved.get());
    assertFalse(modalVisible.get());
  }

  @Test void importsExplicitlyRetriesSameAttemptAndProtectsContextAndTokenChanges() throws Exception {
    Files.writeString(input, TEXT, StandardCharsets.UTF_8);
    AtomicReference<MTRepositoryStateListener> listener = new AtomicReference<>();
    MTRepository repo = (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[]{MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> PROJECT;
          case "getTitle" -> "Synthetic";
          default -> throw new UnsupportedOperationException(m.getName());
        });
    MTRepository otherRepo = (MTRepository) Proxy.newProxyInstance(MTRepository.class.getClassLoader(),
        new Class<?>[]{MTRepository.class}, (p, m, a) -> switch (m.getName()) {
          case "getUUID" -> "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
          case "getTitle" -> "Silent change";
          default -> throw new UnsupportedOperationException(m.getName());
        });
    AtomicReference<MTRepository> currentRepo = new AtomicReference<>(repo);
    MTStore store = (MTStore) Proxy.newProxyInstance(MTStore.class.getClassLoader(),
        new Class<?>[]{MTStore.class}, (p, m, a) -> switch (m.getName()) {
          case "getCurrentRepository" -> currentRepo.get();
          case "addRepositoryStateListener" -> { listener.set((MTRepositoryStateListener) a[0]); yield null; }
          case "removeRepositoryStateListener" -> { listener.set(null); yield null; }
          default -> throw new UnsupportedOperationException(m.getName());
        });

    AtomicInteger puts = new AtomicInteger(), uniqueIds = new AtomicInteger();
    AtomicReference<String> firstId = new AtomicReference<>(), retryId = new AtomicReference<>(), thirdId = new AtomicReference<>();
    AtomicReference<byte[]> firstBody = new AtomicReference<>(), thirdBody = new AtomicReference<>();
    AtomicReference<CountDownLatch> firstStarted = new AtomicReference<>(new CountDownLatch(1));
    AtomicReference<CountDownLatch> releaseFirst = new AtomicReference<>(new CountDownLatch(1));
    AtomicBoolean holdProjectCheckAfterConfirm = new AtomicBoolean();
    AtomicBoolean holdNextProjectCheck = new AtomicBoolean();
    CountDownLatch projectCheckStarted = new CountDownLatch(1);
    CountDownLatch releaseProjectCheck = new CountDownLatch(1);
    AtomicBoolean returnErrorOnThird = new AtomicBoolean(true);
    var executor = Executors.newCachedThreadPool();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.setExecutor(executor);
    server.createContext("/", e -> {
      try {
        String path = e.getRequestURI().getPath(), response;
        if (path.equals("/health")) {
          response = "{\"ok\":true}";
        } else {
          assertEquals("Bearer " + TOKEN, e.getRequestHeaders().getFirst("Authorization"));
          if (path.equals("/v1/chat")) {
            response = "{\"sessionId\":\"s1\",\"reply\":\"ok\",\"toolsUsed\":[],\"error\":null}";
          } else if (path.equals("/v1/session/model")) {
            response = "{\"sessionId\":\"s1\",\"provider\":null,\"model\":null}";
          } else if (path.equals("/v1/session/project")) {
            if (holdNextProjectCheck.compareAndSet(true, false)) {
              projectCheckStarted.countDown();
              assertTrue(releaseProjectCheck.await(5, TimeUnit.SECONDS));
            }
            response = "{\"sessionId\":\"s1\",\"projectId\":\"" + PROJECT + "\"}";
          } else if (path.startsWith("/v1/projects/" + PROJECT + "/sources/")) {
            assertEquals("PUT", e.getRequestMethod());
            assertEquals("no-store", e.getRequestHeaders().getFirst("Cache-Control"));
            assertEquals("text/plain; charset=utf-8", e.getRequestHeaders().getFirst("Content-Type"));
            byte[] body = e.getRequestBody().readAllBytes();
            int call = puts.incrementAndGet();
            String id = path.substring(path.lastIndexOf('/') + 1);
            if (call == 1) {
              firstId.set(id);
              firstBody.set(body);
              uniqueIds.incrementAndGet();
              firstStarted.get().countDown();
              assertTrue(releaseFirst.get().await(5, TimeUnit.SECONDS));
            } else if (call == 2) {
              retryId.set(id);
              assertEquals(firstId.get(), id);
              assertArrayEquals(firstBody.get(), body);
            } else {
              thirdId.set(id);
              thirdBody.set(body);
              uniqueIds.incrementAndGet();
            }
            if (call == 3 && returnErrorOnThird.get()) {
              byte[] failure = ("{\"error\":\"" + TOKEN + "\"}").getBytes(StandardCharsets.UTF_8);
              e.sendResponseHeaders(503, failure.length);
              e.getResponseBody().write(failure);
              e.close();
              return;
            }
            String sourceText = new String(body, StandardCharsets.UTF_8);
            String json = "{\"version\":1,\"project_id\":\"" + PROJECT + "\",\"source_id\":\"" + id
                + "\",\"sha256\":\"" + digest(sourceText) + "\",\"text\":\""
                + sourceText.replace("\n", "\\n") + "\"}";
            byte[] bytes = json.getBytes(StandardCharsets.UTF_8);
            e.sendResponseHeaders(200, bytes.length);
            e.getResponseBody().write(bytes);
            e.close();
            return;
          } else if (path.equals("/v1/settings")) {
            // The status line asks for the settings; this agent has none.
            byte[] none = "{}".getBytes(StandardCharsets.UTF_8);
            e.sendResponseHeaders(200, none.length);
            e.getResponseBody().write(none);
            e.close();
            return;
          } else {
            throw new AssertionError("Unexpected path: " + path);
          }
        }
        byte[] bytes = response.getBytes(StandardCharsets.UTF_8);
        e.sendResponseHeaders(200, bytes.length);
        e.getResponseBody().write(bytes);
        e.close();
      } catch (Exception ex) { e.close(); }
    });
    server.start();
    String url = System.getProperty("jaine.agent.baseUrl"), token = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", TOKEN);
    AtomicReference<JaineChatPanel> panelRef = new AtomicReference<>();
    AtomicBoolean changeContextDuringChoose = new AtomicBoolean(true);
    AtomicBoolean changeTokenDuringRetry = new AtomicBoolean();
    AtomicBoolean expectedUnknown = new AtomicBoolean(false);
    AtomicInteger dialogCloses = new AtomicInteger();
    try {
      SwingUtilities.invokeAndWait(() -> panelRef.set(new JaineChatPanel(store, (p, m, i) -> null,
          (p, m, o, i) -> null, (p, retry) -> null, p -> false,
          new JaineChatPanel.ArtifactDialog() {
            public Object choose(JPanel p, String message, Object[] options) { return null; }
            public void show(JPanel p, AgentClient.Artifact artifact) {}
            public void close() {}
          }, new JaineChatPanel.SourceDialog() {
            public Object choose(JPanel p, String message, Object[] options) { return null; }
            public void show(JPanel p, AgentClient.Source source) {}
            public void close() {}
          }, new JaineChatPanel.SourceImportDialog() {
            public Path chooseFile(JPanel p, String projectId) {
              assertEquals(PROJECT, projectId);
              if (changeContextDuringChoose.compareAndSet(true, false)) listener.get().workspaceOpened(null);
              return input;
            }
            public boolean confirmImport(JPanel p, String fileName, int bytes, String projectId) {
              assertEquals("panel.txt", fileName);
              assertEquals(TEXT.getBytes(StandardCharsets.UTF_8).length, bytes);
              assertEquals(PROJECT, projectId);
              if (holdProjectCheckAfterConfirm.compareAndSet(true, false))
                holdNextProjectCheck.set(true);
              return true;
            }
            public boolean confirmRetry(JPanel p, String sourceId, int bytes, boolean outcomeUnknown) {
              assertEquals(TEXT.getBytes(StandardCharsets.UTF_8).length, bytes);
              assertEquals(expectedUnknown.get(), outcomeUnknown);
              if (changeTokenDuringRetry.compareAndSet(true, false))
                System.setProperty("jaine.agent.token", "changed-token");
              return true;
            }
            public boolean confirmAbandon(JPanel p, String sourceId) { return true; }
            public void close() { dialogCloses.incrementAndGet(); }
          })));
      JaineChatPanel panel = panelRef.get();
      click(panel, "importSource");
      awaitText(panel, "history", "aktiv session");
      ready(panel);
      assertEquals(0, puts.get());

      send(panel);
      click(panel, "importSource");
      ready(panel);
      assertEquals(0, puts.get());
      assertTrue(dialogCloses.get() > 0);

      send(panel);
      holdProjectCheckAfterConfirm.set(true);
      click(panel, "importSource");
      assertTrue(projectCheckStarted.await(5, TimeUnit.SECONDS));
      currentRepo.set(otherRepo);
      releaseProjectCheck.countDown();
      awaitEnabled(panel, "importSource");
      assertEquals(0, puts.get());
      assertEquals("Återuppta import", text(panel, "importSource"));
      currentRepo.set(repo);

      click(panel, "importSource");
      assertTrue(firstStarted.get().await(5, TimeUnit.SECONDS));
      SwingUtilities.invokeAndWait(() -> listener.get().workspaceOpened(null));
      releaseFirst.get().countDown();
      awaitEnabled(panel, "importSource");
      assertEquals("Återuppta import", text(panel, "importSource"));
      assertEquals(1, puts.get());
      expectedUnknown.set(true);
      assertFalse(text(panel, "history").contains("Källa importerad"));

      send(panel);
      changeTokenDuringRetry.set(true);
      click(panel, "importSource");
      ready(panel);
      assertEquals(1, puts.get());
      assertEquals("Återuppta import", text(panel, "importSource"));
      System.setProperty("jaine.agent.token", TOKEN);

      click(panel, "importSource");
      awaitText(panel, "history", "Källa importerad till projekt");
      ready(panel);
      assertEquals(2, puts.get());
      assertEquals(firstId.get(), retryId.get());
      assertEquals(1, uniqueIds.get());
      assertArrayEquals(TEXT.getBytes(StandardCharsets.UTF_8), firstBody.get());
      assertFalse(text(panel, "history").contains(TOKEN));

      click(panel, "importSource");
      awaitText(panel, "history", "utfall är okänt");
      ready(panel);
      assertEquals(3, puts.get());
      assertNotEquals(firstId.get(), thirdId.get());
      assertArrayEquals(TEXT.getBytes(StandardCharsets.UTF_8), thirdBody.get());
      assertFalse(text(panel, "history").contains(TOKEN));
      click(panel, "abandonSourceImport");
      awaitText(panel, "history", "importförsök övergivet");
      ready(panel);
      assertEquals("Importera källa", text(panel, "importSource"));
    } finally {
      releaseFirst.get().countDown();
      releaseProjectCheck.countDown();
      if (panelRef.get() != null) SwingUtilities.invokeAndWait(panelRef.get()::dispose);
      server.stop(0);
      executor.shutdownNow();
      restore("jaine.agent.baseUrl", url);
      restore("jaine.agent.token", token);
    }
  }
}
