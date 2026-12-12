package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.time.Duration;
import java.util.List;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import org.junit.jupiter.api.Test;

public final class ChangeFollowerTest {
  private static void check(boolean value, String message) { if (!value) throw new AssertionError(message); }

  @Test
  void followingStartsFromNowReportsTheModelsAndSurvivesAnAgentThatGoesAway() throws Exception {
    List<String> queries = new java.util.concurrent.CopyOnWriteArrayList<>();
    AtomicInteger calls = new AtomicInteger();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/v1/changes", exchange -> {
      String query = String.valueOf(exchange.getRequestURI().getQuery());
      queries.add(query);
      int call = calls.incrementAndGet();
      String json;
      int status = 200;
      if (call == 1) json = "{\"latest\":5,\"changes\":[]}";
      else if (call == 2) { status = 500; json = "{}"; }
      else if (call == 3) json = "{\"latest\":7,\"changes\":[{\"seq\":6,\"repositoryId\":\"r\",\"tool\":\"update_titles\","
          + "\"targets\":{\"modelId\":[\"m1\"]}},{\"seq\":7,\"repositoryId\":\"r\",\"tool\":\"create_process_model\",\"targets\":{\"modelIds\":[\"m2\"]},"
          + "\"createdModelId\":\"m3\"}]}";
      else {
        try { Thread.sleep(200); } catch (InterruptedException ignored) { }
        json = "{\"latest\":7,\"changes\":[]}";
      }
      byte[] bytes = json.getBytes(StandardCharsets.UTF_8);
      exchange.sendResponseHeaders(status, bytes.length);
      exchange.getResponseBody().write(bytes);
      exchange.close();
    });
    server.start();
    String previousUrl = System.getProperty("jaine.agent.baseUrl");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    ChangeFollower follower = null;
    try {
      BlockingQueue<List<AgentClient.Change>> reported = new LinkedBlockingQueue<>();
      follower = new ChangeFollower(new AgentClient(), reported::add, Duration.ofMillis(20));
      follower.start();
      List<AgentClient.Change> changes = reported.poll(10, TimeUnit.SECONDS);
      check(changes != null && changes.size() == 2, "Changes not reported");
      check(changes.get(0).modelIds().equals(List.of("m1")) && changes.get(1).modelIds().equals(List.of("m2")),
          "Models not read");
      check(changes.get(0).createdModelId() == null && "m3".equals(changes.get(1).createdModelId()),
          "The created model was not read");
      check(queries.get(0).equals("null"), "The first call must have no start");
      check(queries.get(2).startsWith("since=5&"), "Following did not continue from the first answer: " + queries);
      follower.stop();
      int after = calls.get();
      Thread.sleep(500);
      check(calls.get() <= after + 1, "Following went on after stop");
    } finally {
      if (follower != null) follower.stop();
      server.stop(0);
      if (previousUrl == null) System.clearProperty("jaine.agent.baseUrl");
      else System.setProperty("jaine.agent.baseUrl", previousUrl);
    }
  }
}
