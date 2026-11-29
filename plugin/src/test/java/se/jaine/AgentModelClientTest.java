package se.jaine;

import com.sun.net.httpserver.HttpServer;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import org.junit.jupiter.api.Test;

public final class AgentModelClientTest {
  private static void check(boolean value, String message) { if (!value) throw new AssertionError(message); }
  @Test
  void syntheticHttpResponses() throws Exception {
    AtomicReference<String> response = new AtomicReference<>("{}");
    AtomicReference<String> query = new AtomicReference<>();
    AtomicReference<String> body = new AtomicReference<>();
    AtomicInteger status = new AtomicInteger(200);
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/v1", exchange -> {
      check("Bearer synthetic-token".equals(exchange.getRequestHeaders().getFirst("Authorization")), "Authorization saknas");
      query.set(exchange.getRequestURI().getRawQuery());
      body.set(new String(exchange.getRequestBody().readAllBytes(), StandardCharsets.UTF_8));
      byte[] bytes = response.get().getBytes(StandardCharsets.UTF_8);
      exchange.sendResponseHeaders(status.get(), bytes.length);
      exchange.getResponseBody().write(bytes); exchange.close();
    });
    server.start();
    String previousUrl = System.getProperty("jaine.agent.baseUrl");
    String previousToken = System.getProperty("jaine.agent.token");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    System.setProperty("jaine.agent.token", "synthetic-token");
    try {
      AgentClient client = new AgentClient();
      response.set("{\"providers\":[{\"id\":\"other\"},{\"id\":\"ollama\",\"enabled\":true,\"status\":\"reachable\",\"models\":[\"model\\u002d1\",\"quoted\\\"model\"]}]}");
      check(client.ollamaProvider().models().equals(java.util.List.of("model-1", "quoted\"model")), "Fel modellista");
      response.set("{\"sessionId\":\"a +/?\",\"provider\":null,\"model\":null}");
      check(client.readModel("a +/?") == null && "sessionId=a+%2B%2F%3F".equals(query.get()), "Query eller nullval fel");
      response.set("{\"sessionId\":\"a +/?\",\"provider\":\"ollama\",\"model\":\"quoted\\\"model\"}");
      check(client.selectModel("a +/?", "quoted\"model").model().equals("quoted\"model"), "Modellfel");
      check(body.get().contains("\"model\":\"quoted\\\"model\""), "JSON-escaping saknas");
      for (String invalid : new String[]{"{", "{\"sessionId\":\"different\",\"provider\":null,\"model\":null}",
          "{\"sessionId\":\"a +/?\",\"provider\":null,\"model\":\"m\"}",
          "{\"sessionId\":\"a +/?\",\"sessionId\":\"a +/?\",\"provider\":null,\"model\":null}",
          "{\"sessionId\":\"a +/?\",\"provider\":null,\"model\":null} {}",
          "{\"synthetic-token\":",
          "{\"sessionId\":\"a +/?\",\"provider\":null,\"model\":\"\\u-123\"}"}) {
        response.set(invalid);
        try { client.readModel("a +/?"); throw new AssertionError("Ogiltigt svar accepterades"); }
        catch (java.io.IOException expected) { check(!expected.getMessage().contains("synthetic-token"), "Token läckte"); }
      }
      status.set(401); response.set("{\"error\":\"synthetic-token\"}");
      try { client.ollamaProvider(); throw new AssertionError("HTTP-fel accepterades"); }
      catch (AgentClient.ApiException expected) {
        check(expected.status() == 401 && !expected.getMessage().contains("synthetic-token"), "HTTP-fel läckte token");
      }
    } finally {
      server.stop(0);
      restoreProperty("jaine.agent.baseUrl", previousUrl);
      restoreProperty("jaine.agent.token", previousToken);
    }
  }

  private static void restoreProperty(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }
}
