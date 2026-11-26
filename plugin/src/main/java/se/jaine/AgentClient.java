package se.jaine;

import java.io.IOException;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.time.Duration;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;

/** Minimal HTTP client for JAIne agent POST /v1/chat (no JSON library). */
public final class AgentClient {

  public record ChatResult(int httpStatus, String sessionId, String reply, List<String> toolsUsed, String error) {}

  private final HttpClient http =
      HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(10)).build();

  public ChatResult chat(String message, String sessionId, String repositoryId, String repositoryName)
      throws IOException, InterruptedException {
    String body =
        "{"
            + (sessionId != null && !sessionId.isBlank()
                ? "\"sessionId\":" + jsonString(sessionId) + ","
                : "")
            + "\"message\":"
            + jsonString(message)
            + ","
            + "\"context\":{"
            + "\"repositoryId\":"
            + jsonString(repositoryId)
            + (repositoryName != null && !repositoryName.isBlank()
                ? ",\"repositoryName\":" + jsonString(repositoryName)
                : "")
            + "}"
            + "}";

    HttpRequest req =
        HttpRequest.newBuilder(URI.create(JaineConfig.agentBaseUrl() + "/v1/chat"))
            .timeout(Duration.ofSeconds(180))
            .header("Authorization", "Bearer " + JaineConfig.agentToken())
            .header("Content-Type", "application/json")
            .POST(HttpRequest.BodyPublishers.ofString(body))
            .build();

    HttpResponse<String> res = http.send(req, HttpResponse.BodyHandlers.ofString());
    String json = Objects.requireNonNullElse(res.body(), "");
    return new ChatResult(
        res.statusCode(),
        extractString(json, "sessionId"),
        extractString(json, "reply"),
        extractStringArray(json, "toolsUsed"),
        extractNullableString(json, "error"));
  }

  public boolean healthOk() {
    try {
      HttpRequest req =
          HttpRequest.newBuilder(URI.create(JaineConfig.agentBaseUrl() + "/health"))
              .timeout(Duration.ofSeconds(3))
              .GET()
              .build();
      HttpResponse<String> res = http.send(req, HttpResponse.BodyHandlers.ofString());
      return res.statusCode() == 200 && res.body() != null && res.body().contains("\"ok\":true");
    } catch (Exception e) {
      return false;
    }
  }

  static String jsonString(String s) {
    StringBuilder sb = new StringBuilder("\"");
    for (int i = 0; i < s.length(); i++) {
      char c = s.charAt(i);
      switch (c) {
        case '\\' -> sb.append("\\\\");
        case '"' -> sb.append("\\\"");
        case '\n' -> sb.append("\\n");
        case '\r' -> sb.append("\\r");
        case '\t' -> sb.append("\\t");
        default -> {
          if (c < 0x20) {
            sb.append(String.format("\\u%04x", (int) c));
          } else {
            sb.append(c);
          }
        }
      }
    }
    return sb.append('"').toString();
  }

  static String extractString(String json, String key) {
    String v = extractNullableString(json, key);
    return v == null ? "" : v;
  }

  static String extractNullableString(String json, String key) {
    String needle = "\"" + key + "\"";
    int i = json.indexOf(needle);
    if (i < 0) {
      return null;
    }
    int colon = json.indexOf(':', i + needle.length());
    if (colon < 0) {
      return null;
    }
    int p = colon + 1;
    while (p < json.length() && Character.isWhitespace(json.charAt(p))) {
      p++;
    }
    if (p >= json.length()) {
      return null;
    }
    if (json.startsWith("null", p)) {
      return null;
    }
    if (json.charAt(p) != '"') {
      return null;
    }
    StringBuilder out = new StringBuilder();
    boolean esc = false;
    for (int j = p + 1; j < json.length(); j++) {
      char c = json.charAt(j);
      if (esc) {
        out.append(
            switch (c) {
              case 'n' -> '\n';
              case 'r' -> '\r';
              case 't' -> '\t';
              case '"' -> '"';
              case '\\' -> '\\';
              default -> c;
            });
        esc = false;
      } else if (c == '\\') {
        esc = true;
      } else if (c == '"') {
        return out.toString();
      } else {
        out.append(c);
      }
    }
    return out.toString();
  }

  static List<String> extractStringArray(String json, String key) {
    List<String> list = new ArrayList<>();
    String needle = "\"" + key + "\"";
    int i = json.indexOf(needle);
    if (i < 0) {
      return list;
    }
    int lb = json.indexOf('[', i + needle.length());
    int rb = json.indexOf(']', lb);
    if (lb < 0 || rb < 0) {
      return list;
    }
    String inner = json.substring(lb + 1, rb);
    int p = 0;
    while (p < inner.length()) {
      int q1 = inner.indexOf('"', p);
      if (q1 < 0) {
        break;
      }
      StringBuilder s = new StringBuilder();
      boolean esc = false;
      int j = q1 + 1;
      for (; j < inner.length(); j++) {
        char c = inner.charAt(j);
        if (esc) {
          s.append(c);
          esc = false;
        } else if (c == '\\') {
          esc = true;
        } else if (c == '"') {
          list.add(s.toString());
          p = j + 1;
          break;
        } else {
          s.append(c);
        }
      }
      if (j >= inner.length()) {
        break;
      }
    }
    return list;
  }
}
