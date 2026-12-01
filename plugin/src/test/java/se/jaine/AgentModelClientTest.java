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
  void providerWithoutInlineModelsUsesCommonModelCatalog() throws Exception {
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/v1", exchange -> {
      String json = switch (exchange.getRequestURI().getPath()) {
        case "/v1/providers" -> "{\"providers\":[{\"id\":\"future\",\"enabled\":true,\"status\":\"login_required\",\"models\":null}]}";
        case "/v1/providers/future/models" -> "{\"models\":[{\"id\":\"model-1\",\"name\":\"Model One\",\"metadata\":{}}]}";
        default -> throw new AssertionError("Unexpected path");
      };
      byte[] bytes = json.getBytes(StandardCharsets.UTF_8);
      exchange.sendResponseHeaders(200, bytes.length);
      exchange.getResponseBody().write(bytes);
      exchange.close();
    });
    server.start();
    String previousUrl = System.getProperty("jaine.agent.baseUrl");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    try {
      AgentClient.Provider provider = new AgentClient().provider("future");
      check("reachable".equals(provider.status()) && provider.models().equals(java.util.List.of("model-1")),
          "Shared model catalogue was not used");
    } finally {
      server.stop(0);
      restoreProperty("jaine.agent.baseUrl", previousUrl);
    }
  }

  @Test
  void aChangeIsAskedAboutAndTheAnswerIsSentBeforeTheReply() throws Exception {
    java.util.List<String> bodies = new java.util.concurrent.CopyOnWriteArrayList<>();
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/v1", exchange -> {
      String path = exchange.getRequestURI().getPath();
      bodies.add(path + " " + new String(exchange.getRequestBody().readAllBytes(), StandardCharsets.UTF_8));
      String json = path.equals("/v1/chat")
          ? "{\"approval\":{\"id\":\"a1\",\"tool\":\"lock_write_repository\",\"destructive\":false,"
              + "\"sessionApprovable\":true,\"expiresInSeconds\":600,\"arguments\":{\"repositoryId\":\"r\"}}}"
          : "{\"sessionId\":\"s1\",\"reply\":\"Klart\",\"toolsUsed\":[\"lock_write_repository\"],\"error\":null}";
      byte[] bytes = json.getBytes(StandardCharsets.UTF_8);
      exchange.sendResponseHeaders(200, bytes.length);
      exchange.getResponseBody().write(bytes);
      exchange.close();
    });
    server.start();
    String previousUrl = System.getProperty("jaine.agent.baseUrl");
    System.setProperty("jaine.agent.baseUrl", "http://127.0.0.1:" + server.getAddress().getPort());
    try {
      AtomicReference<AgentClient.ApprovalRequest> asked = new AtomicReference<>();
      AgentClient.ChatResult result = new AgentClient().chatInteractive("Byt namn", "s1", "r", "Repo",
          "11111111-1111-4111-8111-111111111111", "Sälja", null,
          request -> { asked.set(request); return AgentClient.Decision.APPROVE_SESSION; });
      check("lock_write_repository".equals(asked.get().tool()) && asked.get().sessionApprovable(), "Question not shown");
      check(asked.get().arguments().contains("repositoryId"), "Arguments missing");
      check("Klart".equals(result.reply()) && result.error() == null, "Reply missing");
      check(bodies.get(0).contains("\"interactiveApproval\":true"), "Approval mode not requested");
      check(bodies.get(0).contains("\"modelId\":\"11111111-1111-4111-8111-111111111111\"")
          && bodies.get(0).contains("\"modelTitle\":\"Sälja\""), "Active model not sent");
      check(bodies.get(1).startsWith("/v1/approvals/a1 ") && bodies.get(1).contains("\"approve\":true")
          && bodies.get(1).contains("\"forSession\":true"), "Answer not sent");
      bodies.clear();
      new AgentClient().chatInteractive("Byt namn", "s1", "r", "Repo", null, request -> AgentClient.Decision.DENY);
      check(bodies.get(1).contains("\"approve\":false") && !bodies.get(1).contains("forSession"), "Denial not sent");
    } finally {
      server.stop(0);
      restoreProperty("jaine.agent.baseUrl", previousUrl);
    }
  }

  @Test
  void syntheticHttpResponses() throws Exception {
    AtomicReference<String> response = new AtomicReference<>("{}");
    AtomicReference<String> query = new AtomicReference<>();
    AtomicReference<String> body = new AtomicReference<>();
    AtomicInteger status = new AtomicInteger(200);
    HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    server.createContext("/v1", exchange -> {
      check("Bearer synthetic-token".equals(exchange.getRequestHeaders().getFirst("Authorization")), "Authorization missing");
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
      check(client.provider("ollama").models().equals(java.util.List.of("model-1", "quoted\"model")), "Wrong model list");
      response.set("{\"sessionId\":\"a +/?\",\"provider\":null,\"model\":null}");
      check(client.readModel("a +/?") == null && "sessionId=a+%2B%2F%3F".equals(query.get()), "Query or null choice wrong");
      response.set("{\"sessionId\":\"a +/?\",\"provider\":\"ollama\",\"model\":\"quoted\\\"model\"}");
      check(client.selectModel("a +/?", "ollama", "quoted\"model").model().equals("quoted\"model"), "Wrong model");
      check(body.get().contains("\"model\":\"quoted\\\"model\""), "JSON escaping missing");
      AgentClient.AgentTarget target = AgentClient.AgentTarget.current();
      response.set("{\"providers\":[{\"id\":\"ollama\",\"enabled\":true,\"requiresLogin\":false},"
          + "{\"id\":\"copilot-2c8-grounded\",\"enabled\":true,\"requiresLogin\":true},"
          + "{\"id\":\"future\",\"enabled\":true,\"requiresLogin\":false}]}");
      check(client.providers(target).size() == 3 && client.providers(target).get(1).requiresLogin(),
          "Wrong generic provider list");
      response.set("{\"models\":[{\"id\":\"model-1\",\"name\":\"Model One\",\"metadata\":{\"cost\":1}}]}");
      check(client.providerModels(target, "future").get(0).id().equals("model-1"), "Wrong generic model list");
      response.set("{\"status\":\"pending\"}");
      client.beginProviderLogin(target, "copilot-2c8-grounded");
      response.set("{\"status\":\"ready\"}");
      check(client.providerLoginStatus(target, "copilot-2c8-grounded").equals("ready"), "Wrong login status");
      response.set("{\"sessionId\":\"session-1\",\"provider\":\"future\",\"model\":\"model-1\"}");
      check(client.createProviderSession(target, "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
          "future", "model-1", () -> true).sessionId().equals("session-1"), "Wrong generic session");
      check(body.get().contains("\"provider\":\"future\""), "Wrong provider in session request");
      try {
        client.createProviderSession(target, "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "future", "model-1", () -> false);
        throw new AssertionError("Stale context was accepted");
      } catch (AgentClient.PreflightException expected) { }
      for (String invalid : new String[]{"{", "{\"sessionId\":\"different\",\"provider\":null,\"model\":null}",
          "{\"sessionId\":\"a +/?\",\"provider\":null,\"model\":\"m\"}",
          "{\"sessionId\":\"a +/?\",\"sessionId\":\"a +/?\",\"provider\":null,\"model\":null}",
          "{\"sessionId\":\"a +/?\",\"provider\":null,\"model\":null} {}",
          "{\"synthetic-token\":",
          "{\"sessionId\":\"a +/?\",\"provider\":null,\"model\":\"\\u-123\"}"}) {
        response.set(invalid);
        try { client.readModel("a +/?"); throw new AssertionError("Invalid response was accepted"); }
        catch (java.io.IOException expected) { check(!expected.getMessage().contains("synthetic-token"), "Token leaked"); }
      }
      status.set(401); response.set("{\"error\":\"synthetic-token\"}");
      try { client.provider("ollama"); throw new AssertionError("HTTP error was accepted"); }
      catch (AgentClient.ApiException expected) {
        check(expected.status() == 401 && !expected.getMessage().contains("synthetic-token"), "HTTP error leaked the token");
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
